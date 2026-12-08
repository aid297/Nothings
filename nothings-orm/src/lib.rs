extern crate self as nothings_orm;

pub mod condition;
pub mod driver;
pub mod entity;
pub mod join;
pub mod query;
pub mod repository;
pub mod row;
pub mod schema;
pub mod value;

pub use nothings_macros::NOrmEntity;
pub use nothings_macros::NOrmDeserialize;

/// 派生宏 `NOrmDeserialize` 生成代码引用的 serde 路径。仅在 `serde` feature 开启时存在。
#[cfg(feature = "serde")]
pub use serde;
