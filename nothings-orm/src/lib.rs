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

#[cfg(feature = "async-tokio")]
pub mod async_repository;

pub use nothings_macros::NOrmEntity;
pub use nothings_macros::NOrmDeserialize;

/// 派生宏 `NOrmDeserialize` 生成代码引用的 serde 路径。仅在 `serde` feature 开启时存在。
#[cfg(feature = "serde")]
pub use serde;

/// 异步仓储（需开启 `async-tokio` feature）。spawn_blocking 包装同步驱动。
#[cfg(feature = "async-tokio")]
pub use async_repository::NOrmAsyncRepository;
