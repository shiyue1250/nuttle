//! 团队：团队、团队来源、企业版。

#[cfg(feature = "team")]
pub(crate) mod team;
#[cfg(feature = "team")]
pub(crate) mod team_sources;
#[cfg(not(feature = "team"))]
mod team_off;
#[cfg(not(feature = "team"))]
pub(crate) use team_off::*;
pub(crate) mod team_sources_schema;
pub(crate) mod enterprise;
