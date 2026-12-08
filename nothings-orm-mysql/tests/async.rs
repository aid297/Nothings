//! 异步仓储的 MySQL 集成测试（真库，需 NOTHINGS_MYSQL_DSN）。
//! 每个测试自建独立 database 并在结束时清理，避免污染。

#![allow(dead_code)]

use nothings_orm::value::NOrmValue;
use nothings_orm::NOrmAsyncRepository;
use nothings_orm_mysql::NOrmMysqlDriver;
mod common;
use common::{User, user};

// 编译期断言：MySQL 驱动必须 Send
const _: () = {
    fn assert_send<T: Send>() {}
    fn check() { assert_send::<NOrmMysqlDriver>(); }
};

struct AsyncDb {
    admin: NOrmMysqlDriver,
    db: String,
}

impl AsyncDb {
    fn new(tag: &str) -> Self {
        let base = std::env::var("NOTHINGS_MYSQL_DSN")
            .expect("必须设置 NOTHINGS_MYSQL_DSN")
            .trim_end_matches('/')
            .to_string();
        let db = format!("nothings_async_{}_{}", tag, std::process::id());
        let mut admin = NOrmMysqlDriver::connect(&base).unwrap();
        admin.execute_ddl(&format!("DROP DATABASE IF EXISTS `{db}`")).unwrap();
        admin.execute_ddl(&format!("CREATE DATABASE `{db}`")).unwrap();
        let mut d = NOrmMysqlDriver::connect(&format!("{base}/{db}")).unwrap();
        d.execute_ddl(
            "CREATE TABLE users (
                id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
                name VARCHAR(255) NOT NULL UNIQUE,
                email VARCHAR(255) NULL,
                active TINYINT NOT NULL DEFAULT 0,
                payload BLOB NULL
             )",
        )
        .unwrap();
        Self { admin, db }
    }

    fn driver(&self) -> NOrmMysqlDriver {
        let base = std::env::var("NOTHINGS_MYSQL_DSN")
            .unwrap()
            .trim_end_matches('/')
            .to_string();
        NOrmMysqlDriver::connect(&format!("{base}/{}", self.db)).unwrap()
    }
}

impl Drop for AsyncDb {
    fn drop(&mut self) {
        let _ = self.admin.execute_ddl(&format!("DROP DATABASE IF EXISTS `{}`", self.db));
    }
}

#[tokio::test]
async fn async_crud_roundtrip_mysql() {
    let fixture = AsyncDb::new("crud");
    let repo = NOrmAsyncRepository::new(fixture.driver());

    let id = repo.insert(user("alice")).await.unwrap();
    assert!(id >= 1);
    let got = repo.get::<User>(NOrmValue::I64(id)).await.unwrap();
    assert_eq!(got.name, "alice");
    let updated = User { id, name: "alice2".into(), ..user("") };
    assert_eq!(repo.update(updated).await.unwrap(), 1);
    assert_eq!(repo.get::<User>(NOrmValue::I64(id)).await.unwrap().name, "alice2");
    assert_eq!(repo.delete::<User>(NOrmValue::I64(id)).await.unwrap(), 1);
    assert!(repo.find_one::<User>(NOrmValue::I64(id)).await.unwrap().is_none());
}

#[tokio::test]
async fn async_query_and_batch_mysql() {
    let fixture = AsyncDb::new("batch");
    let repo = NOrmAsyncRepository::new(fixture.driver());

    assert_eq!(repo.insert_batch(vec![user("a"), user("b")]).await.unwrap(), 2);
    let rows = repo.query::<User, _, _>(|q| q.r#where("name", "a").all()).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "a");
    assert_eq!(repo.query::<User, _, _>(|q| q.count()).await.unwrap(), 2);
}

#[tokio::test]
async fn async_transaction_rollback_mysql() {
    let fixture = AsyncDb::new("tx");
    let repo = NOrmAsyncRepository::new(fixture.driver());

    repo.transaction(|r| {
        r.insert(&user("committed"))?;
        Ok(())
    })
    .await
    .unwrap();
    let result: Result<(), std::io::Error> = repo
        .transaction(|r| {
            r.insert(&user("rolled_back"))?;
            Err(std::io::Error::other("boom"))
        })
        .await;
    assert!(result.is_err());
    assert_eq!(repo.query::<User, _, _>(|q| q.count()).await.unwrap(), 1);
}
