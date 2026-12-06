//! Private enterprise identity and cache namespace primitives.
//! Activation routes must not be exposed until every asynchronous team consumer holds a
//! namespace lease (D2b). D2a only installs additive storage and verifies signed identities.
pub(crate) mod identity;
pub(crate) mod namespace;
pub(crate) mod transport;
pub(crate) mod session;
pub(crate) mod lifecycle;
#[cfg(feature = "enterprise")]
pub(crate) mod connections;
#[cfg(feature = "enterprise")]
pub(crate) mod sso;
#[cfg(feature = "enterprise")]
pub(crate) mod projects;
#[cfg(feature = "enterprise")]
pub(crate) mod project_commands;
#[cfg(feature = "enterprise")]
pub(crate) mod project_transfers;
#[cfg(feature = "enterprise")]
pub(crate) mod management;
#[cfg(feature = "enterprise")]
pub(crate) mod backup_files;
#[cfg(feature = "enterprise")]
pub(crate) mod hosted_ai;
#[cfg(feature = "enterprise")]
pub(crate) mod speech;

#[cfg(not(feature = "enterprise"))]
mod off;
#[cfg(not(feature = "enterprise"))]
pub(crate) use off::*;

#[cfg(all(test, feature = "enterprise"))]
mod acceptance;

pub(crate) fn init_schema(db:&rusqlite::Connection)->rusqlite::Result<()> {
    namespace::init_schema(db)?;
    project_commands::init_schema(db)
}
