//! 多端：账号、设备互联、中转、手机、推送。

pub(crate) mod account;
pub(crate) mod carry;
pub(crate) mod devlink;
pub(crate) mod relay;
#[cfg(feature = "phone")]
pub(crate) mod phone;
#[cfg(feature = "phone")]
pub(crate) mod phone_app;
#[cfg(feature = "phone")]
pub(crate) mod phone_todo;
#[cfg(not(feature = "phone"))]
mod phone_off;
#[cfg(not(feature = "phone"))]
pub(crate) use phone_off::*;
pub(crate) mod push;
pub(crate) mod subs;
