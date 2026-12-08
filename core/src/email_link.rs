//! Whether requesters can sign in to the portal with a link sent by e-mail: an installation setting
//! kept by the product and changed with the command line, as whether agents can sign in with a
//! local password is (docs/domain-rules.md, "Portal"; ADR 0017). It is switched off only while an
//! identity provider for requesters is configured, and counts as on whenever none is, so that
//! requesters always have a way in.

use sqlx::{PgExecutor, PgPool};

use crate::error::{Result, rule};

/// Whether the e-mail link is switched on, as the product keeps it. Read at every use: the command
/// line changes it while the core runs.
pub async fn switched_on(db: impl PgExecutor<'_>) -> Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT portal_email_link FROM installation_settings")
            .fetch_one(db)
            .await?,
    )
}

/// Whether requesters can sign in with an e-mail link now: when it is switched on, and also when
/// it is switched off but no identity provider for requesters is configured, such as once the
/// provider is gone from the deployment, so that nobody is left without a way in.
pub async fn usable(db: impl PgExecutor<'_>, provider_configured: bool) -> Result<bool> {
    Ok(!provider_configured || switched_on(db).await?)
}

/// As [`usable`], in the transaction that keeps a link to send: the switch is read `FOR SHARE`,
/// so that switching off either comes first, and no link is sent, or waits for the transaction,
/// and voids its link.
pub(crate) async fn usable_for_a_link(
    tx: &mut sqlx::PgConnection,
    provider_configured: bool,
) -> Result<bool> {
    if !provider_configured {
        return Ok(true);
    }
    Ok(
        sqlx::query_scalar("SELECT portal_email_link FROM installation_settings FOR SHARE")
            .fetch_one(tx)
            .await?,
    )
}

/// Switches the e-mail link off: the links not yet followed are void, with their e-mail if still
/// queued, and every session opened with a link ends, while those opened through the identity
/// provider for requesters stay. Refused while no identity provider for requesters is configured.
/// Returns how many sessions ended.
pub async fn switch_off(db: &PgPool, provider_configured: bool) -> Result<u64> {
    if !provider_configured {
        return rule(
            "the e-mail link cannot be switched off while no identity provider for requesters is \
             configured: requesters could not sign in to the portal at all",
        );
    }
    let mut tx = db.begin().await?;
    sqlx::query("SELECT 1 FROM installation_settings FOR UPDATE")
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE installation_settings SET portal_email_link = false")
        .execute(&mut *tx)
        .await?;
    let ended = end_link_sign_ins(&mut tx).await?;
    tx.commit().await?;
    Ok(ended)
}

/// Voids the links not yet followed, then ends the sessions opened with one: in this order, so
/// that a link being followed at the same moment either is voided first, and opens nothing, or
/// opens its session before the sessions are ended. Returns how many sessions ended.
async fn end_link_sign_ins(tx: &mut sqlx::PgConnection) -> Result<u64> {
    sqlx::query("DELETE FROM portal_sign_in_links")
        .execute(&mut *tx)
        .await?;
    Ok(
        sqlx::query("DELETE FROM requester_sessions WHERE opened_with = 'email_link'")
            .execute(&mut *tx)
            .await?
            .rows_affected(),
    )
}

/// Switches the e-mail link back on. Always possible, so that an identity provider for requesters
/// that cannot be reached never locks requesters out.
pub async fn switch_on(db: &PgPool) -> Result<()> {
    sqlx::query("UPDATE installation_settings SET portal_email_link = true")
        .execute(db)
        .await?;
    Ok(())
}

/// What the core does about the e-mail link as it starts: with it switched off and an identity
/// provider for requesters configured, it voids any link and ends any session opened with one
/// still there, such as those of a time the provider was not configured; switched off without a
/// provider, it says that requesters sign in with links all the same. Returns how many sessions
/// ended.
pub async fn at_startup(db: &PgPool, provider_configured: bool) -> Result<u64> {
    if switched_on(db).await? {
        return Ok(0);
    }
    if !provider_configured {
        tracing::warn!(
            "the e-mail link is switched off, but no identity provider for requesters is \
             configured: requesters sign in to the portal with e-mail links until one is, or \
             until `hd sign-in email-link on` switches them back on"
        );
        return Ok(0);
    }
    tracing::info!(
        "the e-mail link is off: requesters sign in to the portal through the identity provider \
         for requesters"
    );
    let mut tx = db.begin().await?;
    let ended = end_link_sign_ins(&mut tx).await?;
    tx.commit().await?;
    if ended > 0 {
        tracing::info!(ended, "portal sessions opened with an e-mail link ended");
    }
    Ok(ended)
}

#[cfg(test)]
mod tests {
    use sqlx::PgPool;

    /// The core starting with the e-mail link off and a provider configured ends the sessions
    /// opened with a link, such as those of a time no provider was configured; without a provider
    /// it ends none, and the switch stays off.
    #[sqlx::test]
    async fn the_core_starting_with_the_e_mail_link_off_ends_link_sessions(db: PgPool) {
        let brightfield = crate::testing::customer(&db, "Brightfield").await;
        let ada = crate::testing::requester(&db, brightfield, "ada@brightfield.test").await;
        let now = crate::auth::tests::now();
        crate::portal::open_session(&db, ada, "ada@brightfield.test", now)
            .await
            .unwrap();
        assert_eq!(super::at_startup(&db, true).await.unwrap(), 0);

        crate::email_link::switch_off(&db, true).await.unwrap();
        crate::portal::open_session(&db, ada, "ada@brightfield.test", now)
            .await
            .unwrap();
        assert_eq!(super::at_startup(&db, false).await.unwrap(), 0);
        assert!(!super::switched_on(&db).await.unwrap());
        assert_eq!(super::at_startup(&db, true).await.unwrap(), 1);
    }

    /// A link asked for as the e-mail link goes off, the request let through before it did, is
    /// not sent: sending reads the switch again with the link it keeps. Without a provider it is.
    #[sqlx::test]
    async fn a_link_asked_for_as_the_e_mail_link_goes_off_is_not_sent(db: PgPool) {
        let brightfield = crate::testing::customer(&db, "Brightfield").await;
        crate::testing::requester(&db, brightfield, "ada@brightfield.test").await;
        let links = crate::portal::LinkSender::new(
            "https://helpdesk.example.com",
            crate::testing::sender(),
        );
        let now = crate::auth::tests::now();
        let limits = crate::sign_in_limits::SignInLimits::for_tests(
            5,
            std::time::Duration::from_secs(15 * 60),
        );
        let send = |provider_configured| {
            crate::portal::send_link(
                &db,
                &links,
                &limits,
                "ada@brightfield.test",
                crate::portal::Language::En,
                provider_configured,
                now,
            )
        };
        let queued = || async {
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM portal_sign_in_mail")
                .fetch_one(&db)
                .await
                .unwrap()
        };
        super::switch_off(&db, true).await.unwrap();
        send(true).await.unwrap();
        assert_eq!(queued().await, 0);
        send(false).await.unwrap();
        assert_eq!(queued().await, 1);
    }
}
