//! 异步仓储：用 `tokio::task::spawn_blocking` 包装同步驱动。
//!
//! 这不是真异步 IO——底层仍是同步驱动（rusqlite / mysql）。它把可能阻塞的
//! 数据库操作移出 tokio 的异步工作线程，避免阻塞 runtime。需要真异步 IO 请用
//! 原生异步驱动（本项目暂不提供）。
//!
//! 设计：`NOrmAsyncRepository<D>` 持有 `Arc<Mutex<D>>` 而非借用，因此可 `Clone`
//! 并在多个 async 任务间共享；每次方法调用在 `spawn_blocking` 内短暂持锁，
//! 构造同步 [`NOrmRepository`] 完成实际工作。驱动只需 `D: Send`。

use std::io::Error;
use std::sync::{Arc, Mutex};

use crate::driver::NOrmDriver;
use crate::entity::NOrmEntity;
use crate::query::NOrmQueryBuilder;
use crate::repository::NOrmRepository;
use crate::value::NOrmValue;

/// 异步仓储。可 Clone 共享同一驱动（内部互斥，数据库操作串行化）。
pub struct NOrmAsyncRepository<D: NOrmDriver> {
    inner: Arc<Mutex<D>>,
}

impl<D: NOrmDriver> Clone for NOrmAsyncRepository<D> {
    fn clone(&self) -> Self {
        Self { inner: Arc::clone(&self.inner) }
    }
}

impl<D: NOrmDriver + Send + 'static> NOrmAsyncRepository<D> {
    /// 用已有同步驱动构造。
    pub fn new(driver: D) -> Self {
        Self { inner: Arc::new(Mutex::new(driver)) }
    }

    /// 在阻塞线程池上执行闭包，闭包拿到驱动的独占可变借用。
    async fn with_driver<F, T>(&self, f: F) -> Result<T, Error>
    where
        F: FnOnce(&mut D) -> Result<T, Error> + Send + 'static,
        T: Send + 'static,
    {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || {
            let mut guard = inner.lock().map_err(|e| Error::other(e.to_string()))?;
            f(&mut guard)
        })
        .await
        .map_err(|e| Error::other(e.to_string()))?
    }

    /// 插入一行，返回主键。
    pub async fn insert<E: NOrmEntity + Send + 'static>(&self, entity: E) -> Result<i64, Error> {
        self.with_driver(move |d| NOrmRepository::new(d).insert(&entity))
            .await
    }

    /// 按主键查找，未找到返回 NotFound。
    pub async fn get<E: NOrmEntity + Send + 'static>(&self, pk: NOrmValue) -> Result<E, Error> {
        self.with_driver(move |d| NOrmRepository::new(d).get::<E>(pk))
            .await
    }

    /// 按主键查找，未找到返回 Ok(None)。
    pub async fn find_one<E: NOrmEntity + Send + 'static>(&self, pk: NOrmValue) -> Result<Option<E>, Error> {
        self.with_driver(move |d| NOrmRepository::new(d).find_one::<E>(pk))
            .await
    }

    /// 查全部。
    pub async fn find_all<E: NOrmEntity + Send + 'static>(&self) -> Result<Vec<E>, Error> {
        self.with_driver(|d| NOrmRepository::new(d).find_all::<E>())
            .await
    }

    /// 按主键更新，返回受影响行数。
    pub async fn update<E: NOrmEntity + Send + 'static>(&self, entity: E) -> Result<usize, Error> {
        self.with_driver(move |d| NOrmRepository::new(d).update(&entity))
            .await
    }

    /// 按主键删除（声明 soft_delete 时走软删除）。
    pub async fn delete<E: NOrmEntity + Send + 'static>(&self, pk: NOrmValue) -> Result<usize, Error> {
        self.with_driver(move |d| NOrmRepository::new(d).delete::<E>(pk))
            .await
    }

    /// 物理删除。
    pub async fn hard_delete<E: NOrmEntity + Send + 'static>(&self, pk: NOrmValue) -> Result<usize, Error> {
        self.with_driver(move |d| NOrmRepository::new(d).hard_delete::<E>(pk))
            .await
    }

    /// 批量插入，返回总行数（整体原子，同同步路径）。
    pub async fn insert_batch<E: NOrmEntity + Send + 'static>(&self, entities: Vec<E>) -> Result<usize, Error> {
        self.with_driver(move |d| NOrmRepository::new(d).insert_batch(&entities))
            .await
    }

    /// 批量 upsert，返回受影响行数（整体原子，同同步路径）。
    pub async fn upsert_batch<E: NOrmEntity + Send + 'static>(&self, entities: Vec<E>) -> Result<usize, Error> {
        self.with_driver(move |d| NOrmRepository::new(d).upsert_batch(&entities))
            .await
    }

    /// 闭包式查询：闭包在阻塞线程内拿到同步查询构建器，可自由组合条件/JOIN/预加载，
    /// 并调用终结方法（`all` / `one` / `count` / `all_with`）。返回值必须 `Send`。
    ///
    /// ```ignore
    /// let rows = repo.query::<User, _, _>(|q| {
    ///     q.r#where("name", "alice").limit(10).all()
    /// }).await?;
    /// ```
    pub async fn query<E, F, T>(&self, f: F) -> Result<T, Error>
    where
        E: NOrmEntity + Send + 'static,
        F: for<'a> FnOnce(&'a mut NOrmQueryBuilder<'a, E, D>) -> Result<T, Error> + Send + 'static,
        T: Send + 'static,
    {
        self.with_driver(move |d| {
            let mut builder = NOrmQueryBuilder::<E, D>::new(d);
            f(&mut builder)
        })
        .await
    }

    /// 闭包式事务：闭包在阻塞线程内拿到同步 Repository，可调用其任意方法；
    /// 返回的 `T` 必须 `Send`。事务语义（含嵌套 savepoint）与同步路径完全一致。
    pub async fn transaction<F, T>(&self, f: F) -> Result<T, Error>
    where
        F: for<'a, 'b> FnOnce(&'a mut NOrmRepository<'b, D>) -> Result<T, Error> + Send + 'static,
        T: Send + 'static,
    {
        self.with_driver(move |d| {
            let mut repo = NOrmRepository::new(d);
            repo.transaction(|r| f(r))
        })
        .await
    }
}
