//! serde::Deserialize 集成测试（需 nothings-orm 开启 `serde` feature）。
//! 用 `cargo test --features serde` 运行。

#![cfg(feature = "serde")]

use nothings_orm::value::{NOrmDateTime, NOrmUtcOffset, NOrmValue};
use nothings_orm::{NOrmDeserialize, NOrmEntity};

#[derive(Debug, NOrmEntity, NOrmDeserialize, PartialEq)]
#[entity(table = "users")]
struct User {
    #[entity(primary_key, column = "id")]
    id: i64,
    #[entity(column = "user_name")]
    name: String,
    #[entity(nullable, column = "email")]
    email: Option<String>,
    #[entity(created_at)]
    created_at: NOrmDateTime,
}

#[test]
fn datetime_deserialize_from_display_format() {
    let dt: NOrmDateTime = serde_json::from_str("\"2026-01-02 03:04:05.123456\"").unwrap();
    assert_eq!(dt, NOrmDateTime::new(2026, 1, 2, 3, 4, 5, 123456).unwrap());
    let dt2: NOrmDateTime = serde_json::from_str("\"2026-01-02 03:04:05\"").unwrap();
    assert_eq!(dt2, NOrmDateTime::new(2026, 1, 2, 3, 4, 5, 0).unwrap());
}

#[test]
fn datetime_deserialize_rejects_invalid() {
    let r: Result<NOrmDateTime, _> = serde_json::from_str("\"not-a-date\"");
    assert!(r.is_err());
}

#[test]
fn utc_offset_deserialize() {
    let off: NOrmUtcOffset = serde_json::from_str("\"+08:00\"").unwrap();
    assert_eq!(off.total_minutes(), 480);
    assert!(serde_json::from_str::<NOrmUtcOffset>("\"bad\"").is_err());
}

#[test]
fn norm_value_deserialize_natural_json() {
    let cases = [
        ("null", NOrmValue::Null),
        ("true", NOrmValue::Bool(true)),
        ("42", NOrmValue::I64(42)),
        ("3.5", NOrmValue::F64(3.5)),
        ("\"hello\"", NOrmValue::Text("hello".into())),
        ("\"2026-01-02 03:04:05\"", NOrmValue::NOrmDateTime(
            NOrmDateTime::new(2026, 1, 2, 3, 4, 5, 0).unwrap()
        )),
    ];
    for (json, expect) in cases {
        let got: NOrmValue = serde_json::from_str(json).unwrap();
        assert_eq!(got, expect, "JSON {json} 解析错误");
    }
    let blob: NOrmValue = serde_json::from_str("[1, 2, 3]").unwrap();
    assert_eq!(blob, NOrmValue::Blob(vec![1, 2, 3]));
}

#[test]
fn entity_deserialize_column_rename_and_option() {
    // JSON 键使用 DB 列名（user_name/email/created_at），不是 Rust 字段名
    let json = r#"{
        "id": 7,
        "user_name": "alice",
        "email": null,
        "created_at": "2026-01-02 03:04:05"
    }"#;
    let user: User = serde_json::from_str(json).unwrap();
    assert_eq!(user.id, 7);
    assert_eq!(user.name, "alice");
    assert!(user.email.is_none());
    assert_eq!(user.created_at, NOrmDateTime::new(2026, 1, 2, 3, 4, 5, 0).unwrap());
}

#[test]
fn entity_deserialize_missing_option_is_none() {
    let json = r#"{"id":8,"user_name":"bob","created_at":"2026-01-02 03:04:05"}"#;
    let user: User = serde_json::from_str(json).unwrap();
    assert!(user.email.is_none(), "缺失的 Option 字段应为 None");
}

#[test]
fn entity_deserialize_rejects_bad_datetime() {
    let json = r#"{"id":9,"user_name":"x","created_at":"bad"}"#;
    assert!(serde_json::from_str::<User>(json).is_err());
}

#[derive(Debug, NOrmEntity, NOrmDeserialize)]
#[entity(table = "authors")]
struct Author {
    #[entity(primary_key, column = "id")]
    id: i64,
    #[entity(column = "name")]
    name: String,
    #[entity(has_many = "books", target = "Book", foreign_key = "author_id")]
    books: Vec<Book>,
}

#[derive(Debug, NOrmEntity, NOrmDeserialize)]
#[entity(table = "books")]
struct Book {
    #[entity(primary_key, column = "id")]
    id: i64,
    #[entity(column = "author_id")]
    author_id: i64,
}

#[test]
fn entity_deserialize_skips_relation_fields() {
    // JSON 不含 books 字段；派生宏应跳过关联字段并用 Vec::default() 初始化
    let json = r#"{"id":1,"name":"alice"}"#;
    let author: Author = serde_json::from_str(json).unwrap();
    assert_eq!(author.id, 1);
    assert_eq!(author.name, "alice");
    assert!(author.books.is_empty(), "关联字段应为空");
}

#[test]
fn entity_deserialize_ignores_extra_relation_key() {
    // 即使 JSON 带了 books 键（关联数据），也应被忽略
    let json = r#"{"id":1,"name":"alice","books":[{"id":2,"author_id":1}]}"#;
    let author: Author = serde_json::from_str(json).unwrap();
    assert!(author.books.is_empty(), "JSON 里的关联键应被忽略");
}
