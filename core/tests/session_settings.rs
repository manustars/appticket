//! The `hd` binary refuses the setting of how long a session through the identity provider
//! lasted, now that sessions last the same however the agent signs in (ADR 0013).

#[allow(dead_code, reason = "not every helper is used here")]
mod common;

use common::{dir, hd};

/// Refused by every command, before the database is reached (one that nothing answers at, so
/// that a command that went on would fail otherwise), naming the settings that replace it.
#[test]
fn the_identity_provider_s_session_hours_are_refused_naming_the_new_settings() {
    let dir = dir();
    for command in [&["serve"][..], &["migrate"], &["sign-in", "check"]] {
        let output = hd(
            &dir,
            command,
            &[
                ("HD_DATABASE_URL", "postgres://hd@127.0.0.1:9/hd"),
                ("HD_OIDC_SESSION_HOURS", "12"),
            ],
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{command:?}");
        for named in [
            "HD_OIDC_SESSION_HOURS",
            "HD_SESSION_MAX_HOURS",
            "HD_SESSION_IDLE_MINUTES",
        ] {
            assert!(stderr.contains(named), "{command:?} {named}: {stderr}");
        }
    }
    // The flag that set it the same, in both its forms.
    for command in [
        &["serve", "--oidc-session-hours", "12"][..],
        &["sign-in", "check", "--oidc-session-hours=12"],
    ] {
        let output = hd(
            &dir,
            command,
            &[("HD_DATABASE_URL", "postgres://hd@127.0.0.1:9/hd")],
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{command:?}");
        for named in [
            "--oidc-session-hours is no longer read",
            "--session-max-hours",
            "--session-idle-minutes",
            "core.session.maxHours",
        ] {
            assert!(stderr.contains(named), "{command:?} {named}: {stderr}");
        }
    }
    // Set to nothing, as a Compose file that passes it along leaves it when .env does not set
    // it, it is no setting.
    let output = hd(&dir, &["openapi"], &[("HD_OIDC_SESSION_HOURS", "")]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::remove_dir_all(dir).unwrap();
}
