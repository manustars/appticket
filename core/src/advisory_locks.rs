//! The classes of the core's advisory locks, the first of the two keys `pg_advisory_xact_lock` takes:
//! one for each thing that takes its turn, listed here together so that none is given twice and
//! no two of them wait for each other. (An add-on's ticket references take their turn under a single
//! 64-bit key instead, which PostgreSQL keeps apart from these.)

/// Password sign-ins as one account.
pub const SIGN_INS_OF_ACCOUNT: i32 = 1;
/// Password sign-ins from one network address.
pub const SIGN_INS_FROM_ADDRESS: i32 = 2;
/// Sign-ins through an identity provider setting out from one network address.
pub const PROVIDER_SIGN_INS_FROM_ADDRESS: i32 = 3;
/// First sign-ins through an identity provider.
pub const FIRST_SIGN_INS: i32 = 4;
/// Portal sign-in links to one e-mail address or requester.
pub const PORTAL_LINKS_TO_ONE: i32 = 5;
/// Requests for portal sign-in links for one account.
pub const LINK_REQUESTS_OF_ACCOUNT: i32 = 6;
/// Requests for portal sign-in links from one network address.
pub const LINK_REQUESTS_FROM_ADDRESS: i32 = 7;
/// Portal sign-in links to new addresses of one domain.
pub const PORTAL_LINKS_TO_DOMAIN: i32 = 8;
/// The names of add-ons: display names given and registrations.
pub const ADDON_NAMES: i32 = 9;
