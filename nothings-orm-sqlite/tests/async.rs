//! 异步仓储的 SQLite 集成测试（spawn_blocking 包装同步驱动）。
//! 验证与同步路径行为一致，且 D: Send 约束成立。

#![allow(dead_code)]

use nothings_orm::repository::NOrmRepository;
use nothings_orm::value::NOrmValue;
use nothings_orm::{NOrmAsyncRepository, NOrmEntity};
use nothings_orm_sqlite::NOrmSqliteDriver;

// 编译期断言：驱动必须 Send 才能用于异步仓储
const _: () = {
    fn assert_send<T: Send>() {}
    fn check() { assert_send::<NOrmSqliteDriver>(); }
};

#[derive(Debug, NOrmEntity)]
#[entity(table = "items")]
struct Item {
    #[entity(primary_key, column = "id")]
    id: i64,
    #[entity(column = "name")]
    name: String,
    #[entity(column = "qty")]
    qty: i64,
}

fn setup() -> NOrmSqliteDriver {
    let mut d = NOrmSqliteDriver::in_memory().unwrap();
    d.execute_batch(
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL, qty INTEGER NOT NULL);",
    )
    .unwrap();
    d
}

fn item(id: i64, name: &str, qty: i64) -> Item {
    Item { id, name: name.into(), qty }
}

#[tokio::test]
async fn async_crud_roundtrip() {
    let repo = NOrmAsyncRepository::new(setup());
    let id = repo.insert(item(1, "a", 10)).await.unwrap();
    assert_eq!(id, 1);

    let got = repo.get::<Item>(NOrmValue::I64(1)).await.unwrap();
    assert_eq!(got.name, "a");
    assert_eq!(got.qty, 10);

    let updated = item(1, "a2", 20);
    assert_eq!(repo.update(updated).await.unwrap(), 1);
    assert_eq!(repo.get::<Item>(NOrmValue::I64(1)).await.unwrap().name, "a2");

    assert_eq!(repo.delete::<Item>(NOrmValue::I64(1)).await.unwrap(), 1);
    assert!(repo.find_one::<Item>(NOrmValue::I64(1)).await.unwrap().is_none());
}

#[tokio::test]
async fn async_query_closure() {
    let repo = NOrmAsyncRepository::new(setup());
    repo.insert_batch(vec![item(1, "a", 1), item(2, "b", 2), item(3, "c", 3)])
        .await
        .unwrap();

    let rows = repo
        .query::<Item, _, _>(|q| {
            q.r#where("qty", NOrmValue::I64(2)).all()
        })
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "b");

    let n = repo.query::<Item, _, _>(|q| q.count()).await.unwrap();
    assert_eq!(n, 3);
}

#[tokio::test]
async fn async_batch_and_upsert() {
    let repo = NOrmAsyncRepository::new(setup());
    assert_eq!(repo.insert_batch(vec![item(1, "a", 1), item(2, "b", 2)]).await.unwrap(), 2);
    // upsert：id=1 更新、id=3 新增
    repo.upsert_batch(vec![item(1, "a2", 9), item(3, "c", 3)]).await.unwrap();
    assert_eq!(repo.get::<Item>(NOrmValue::I64(1)).await.unwrap().name, "a2");
    assert_eq!(repo.query::<Item, _, _>(|q| q.count()).await.unwrap(), 3);
}

#[tokio::test]
async fn async_transaction_commit_and_rollback() {
    let repo = NOrmAsyncRepository::new(setup());

    repo.transaction(|r| {
        r.insert(&item(1, "committed", 1))?;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(repo.query::<Item, _, _>(|q| q.count()).await.unwrap(), 1);

    let result: Result<(), std::io::Error> = repo
        .transaction(|r| {
            r.insert(&item(2, "rolled_back", 2))?;
            Err(std::io::Error::other("boom"))
        })
        .await;
    assert!(result.is_err());
    assert_eq!(repo.query::<Item, _, _>(|q| q.count()).await.unwrap(), 1);
}

#[tokio::test]
async fn async_clone_shared_and_concurrent() {
    let repo = NOrmAsyncRepository::new(setup());
    let r2 = repo.clone();
    // 两个 clone 共享同一驱动（互斥串行），并发插入不冲突
    let (a, b) = tokio::join!(
        async { r2.insert(item(1, "a", 1)).await.unwrap() },
        async { repo.insert(item(2, "b", 2)).await.unwrap() },
    );
    // 两次插入各自返回不同的自增主键；关键是并发无冲突、两行都落库。
    assert_ne!(a, b);
    assert_eq!(repo.query::<Item, _, _>(|q| q.count()).await.unwrap(), 2);
}

#[tokio::test]
async fn async_same_as_sync_behavior() {
    // 同一组操作在同步与异步路径下结果一致
    let mut sync_driver = setup();
    {
        let mut r = NOrmRepository::new(&mut sync_driver);
        r.insert_batch(&[item(1, "a", 1), item(2, "b", 2)]).unwrap();
    }

    let repo = NOrmAsyncRepository::new(setup());
    repo.insert_batch(vec![item(1, "a", 1), item(2, "b", 2)]).await.unwrap();

    let sync_rows = {
        let mut r = NOrmRepository::new(&mut sync_driver);
        r.find_all::<Item>().unwrap()
    };
    let async_rows = repo.find_all::<Item>().await.unwrap();
    assert_eq!(sync_rows.len(), async_rows.len());
    assert_eq!(sync_rows[0].name, async_rows[0].name);
}
