# 50 — ORM 模块设计（GORM 式核心 + 独立驱动）

- 日期：2026-11-18
- 状态：已批准，实现中
- 范围：新增 3 个 crate 的 Phase 1 ORM 能力（NOrmEntity 派生宏、静态 schema、行映射、CRUD、NOrmQueryBuilder、事务）
- 批准计划：`/Users/yujizhou/.workbuddy/plans/swift-beacon-curie-hcGyIdO2.md`

## 背景与目标

仓库 `nothings` 是纯 Rust 工具库，零 DB 驱动、零 SQL、零 async、零 `Deserialize`。用户熟悉 Go 的 GORM（核心 `gorm.io/gorm` + 独立驱动 `gorm.io/driver/mysql`），要求实现类似能力。

Rust 生态主流（sqlx / Diesel / SeaORM）用一个 crate + Cargo feature 编译期选后端；严格对标 GORM 的范式是 rbatis 核心 + 独立 `rbdc-*` 驱动 crate。本设计选后者：根 crate 保持零 DB 依赖，独立 crate「不用就不依赖」，避免 Cargo feature unification 把 bundled C 代码拖进任何下游构建；MySQL 等后续驱动也就能自带版本与 MSRV，不牵动根 crate。

目标：Phase 1 跑通最小闭环；Phase 2（关联 / Migration / 钩子）只规划不实现。

## 模块结构与依赖

```
nothings/                       # 根 crate：只改 Cargo.toml:22 的宏版本号，其余零改动
├── nothings-macros/            # 宏 crate：0.0.2 → 0.0.3，新增 src/entity.rs
├── nothings-orm/               # 核心 crate，零 DB 依赖，全平台可编译
│   └── src/{lib,value,row,schema,entity,driver,repository,query}.rs
└── nothings-orm-sqlite/        # 驱动 crate，仅 native
    └── src/lib.rs              # NOrmSqliteDriver + rusqlite(bundled)
```

- 所有 crate 都是 `crate-type = ["lib"]`。根 crate 在 2026-11-18 的外部改动中已移除 `cdylib` 与 wasm 支持，成为纯 native 库；SQLite 驱动仍放独立 crate，保持根 crate 零 DB 依赖。
- 无 workspace、无 `[features]`，根 `cargo build` 看不到新 crate。
- `rusqlite` 选 bundled（无需下游装系统 SQLite），落地时实测 MSRV ≤ 1.89，不满足则降版本。
- 根 `Cargo.toml:30,37-39` 的 getrandom / aes-gcm 平衡零改动。

## 接口

### 宏属性

```rust
#[derive(NOrmEntity)]
#[entity(table = "users")]
struct User {
    #[entity(primary_key, column = "id")]
    id: i64,
    #[entity(column = "user_name")]
    name: String,
    #[entity(nullable)]            // Option<T> 自动推断
    email: Option<String>,
}
```

解析用 `attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)`，匹配 `Meta::NameValue`（`Lit::Str`）与 `Meta::Path` 标志。不复用 `parse_validator_attrs`（validator 专用手写字符扫描）。

生成 `impl ::nothings_orm::schema::NOrmSchema`（`TABLE` / `COLUMNS`）与 `impl ::nothings_orm::entity::NOrmEntity`（`from_row` / `pk_value`），SQL 类型发射为 `<FieldType as NOrmHasSqlType>::SQL_TYPE`，宏侧不维护映射表。

### 核心 trait（签名级）

```
NOrmValue { Null, Bool, I64, F64, Text, Blob }
NOrmToValue::to_value() -> NOrmValue
NOrmFromValue::from_value(&NOrmValue) -> Result<Self, io::Error>
NOrmSqlType { Integer, Real, Text, Blob }
NOrmHasSqlType::SQL_TYPE: NOrmSqlType

NOrmRow { column_count, column_name, value }
NOrmOwnedRow { Vec<String> + Vec<NOrmValue> }        // 即时物化，规避 stmt 借用

NOrmColumn { field, name, sql_type, nullable, primary_key }
NOrmSchema { const TABLE, const COLUMNS, fn pk() }
NOrmEntity: NOrmSchema { fn from_row<R: NOrmRow>(&R) -> Result<Self, io::Error>; fn pk_value() -> NOrmValue }

NOrmDriver { execute, query, last_insert_id, begin, commit, rollback }
NOrmRepository<'a, D: NOrmDriver> { new, insert, get, find_one, find_all, update, delete, query, transaction }
NOrmQueryBuilder<'a, E, D> { r#where, and_where, or_where, not_where, where_op, or_where_op,
                         where_condition, or_where_condition, not_where_condition,
                         order_by, limit, offset, all, one, count }          // 链式 &mut Self
NOrmCondition<E: NOrmSchema> { eq/ne/gt/ge/lt/le/like/not_like/cmp, in_list/not_in_list,
                       is_null/is_not_null, and/or/group, ! (Not trait) }    // 独立条件树
NOrmOperator { Eq, Ne, Gt, Ge, Lt, Le, Like, NotLike, In, NotIn, IsNull, IsNotNull }
```

### 错误处理

只用 `std::io::Error`，按 `ErrorKind` 编码类别，message 携带结构化细节：

| 场景 | ErrorKind |
| --- | --- |
| DB 文件不存在 / `get` 未找到 | `NotFound`（`find_one` 返回 `Ok(None)`） |
| UNIQUE / PK 冲突 | `AlreadyExists` |
| 行值→Rust 类型失败 / SQL 语法错误 | `InvalidData` |
| 未知列名 / 非法标识符 / 嵌套事务 / 非法参数 | `InvalidInput` |
| 其它连接失败 | `Other` |

orphan rule：不能 `impl From<rusqlite::Error> for io::Error`，驱动 crate 用固有函数 `to_io`。

### 安全边界

- 值一律 `?` + `params: &[NOrmValue]` 参数化；列名/表名不可参数化，必须在 `E::COLUMNS` 白名单内，否则 `InvalidInput`。
- 比较运算符来自 `NOrmOperator` 枚举白名单，SQL 关键字不来自用户输入；`IS NULL` 不接参数；`IN` 空列表折叠为 `0 = 1` / `1 = 1`；递归渲染保证 `?` 数量与参数顺序严格一致。
- 事务单层，嵌套 `InvalidInput`；`Err` 必 rollback；无 savepoint。

## Phase 2：JOIN / 子查询（2026-11-19 落地）

**已实现**（SQL 层，不做嵌套对象聚合）：

```
NOrmJoinKind { Inner, Left, Right, Cross }
NOrmQueryBuilder {
    join::<T: NOrmEntity>(kind, on: &[(&str, &str)]) -> &mut Self
    where_qualified::<T: NOrmSchema>(alias, column, value) -> &mut Self
    where_in_subquery / where_not_in_subquery / where_exists / where_not_exists
    all_with::<T: NOrmFromJoined>() -> Result<Vec<T>, Error>   // 元组 1~4 元
}
NOrmSubquery { new(sql), with_params(sql, params) }
NOrmFromJoined for (A,), (A,B), (A,B,C), (A,B,C,D)
```

- **别名协议**：主表固定 `t0`，第 n 个 JOIN 表为 `tn`。JOIN 查询的 SELECT 列渲染为 `t0.col AS t0_col`、`t1.col AS t1_col`。
- **零宏改动**：新增 `NOrmPrefixedRow`（`row.rs`）实现 `NOrmRow`，把 `tN_col` 剥离前缀呈现为 `col`，让派生宏生成的 `from_row` 原样复用于宽行——这是能不动 `nothings-macros` 的关键。
- **WHERE 渲染扩展**：`NOrmCondition::render_into` 新增 `default_alias` 参数；JOIN 模式下裸列补 `t0.`，`NOrmCondition::qualified::<S>` 构造 `tN.col` 叶子。单表查询传 `None`，SQL 字符串与 Phase 1 完全一致。
- **安全边界**：ON 列必须是安全标识符（字母/数字/下划线，非数字开头）且右列走 `T::COLUMNS` 白名单；子查询 SQL 是调用方字面量、值走 `?` 参数化；两者都不拼接用户输入。
- **驱动零改动**：两驱动本就原样透传任意 SQL + 位置参数，JOIN/子查询直接可用。

**未做**（仍属 YAGNI）：一对多自动去重 count、跨多 JOIN 链的左列类型化校验（当前左列只做标识符校验）。单层关联预加载见下方 Phase 3。

## Phase 3：Preload 单层关联预加载（2026-11-19 落地）

**已实现**：`preload("books")` 先查主表，再用主键批量查关联表，按外键分组填回实体字段。非 JOIN、非 N+1。

```
宏属性：#[entity(has_many = "名", target = "T", foreign_key = "列")] → Vec<T>
        #[entity(belongs_to = "名", target = "T", foreign_key = "列")] → Option<T>
schema：NOrmRelationKind{HasMany,BelongsTo} + NOrmRelation{
          name, kind, foreign_key, target_table, target_columns}
        NOrmSchema::RELATIONS: &'static [NOrmRelation] = &[]   // 带默认值，零破坏
entity：NOrmPreload { fill_relation(&mut self, name, &[NOrmOwnedRow]) } // 独立 trait
query：NOrmQueryBuilder::preload(name: &'static str) where E: NOrmPreload
       NORM_PRELOAD_CHUNK_SIZE = 500
```

**关键机制**：

- **目标类型在宏展开期捕获**：宏生成 `<Book as NOrmEntity>::from_row(row)`，ProcMacro 不需要知道 `Book::TABLE` 值；无 trait object / Any / 函数指针。
- **独立 trait + 闭包存储**：`preload()` 带 `where E: NOrmPreload`，约束烘焙进存入 `preloads` 的闭包；`all()` 的 `impl<E: NOrmEntity>` bound 不变，手写 `NOrmEntity` 不调 `preload()` 零影响。
- **宏改动必要**（与 JOIN 的零宏改动形成对照）：关联字段不能加 SQL trait bound、不进 COLUMNS/from_row/column_value，`from_row` 给 `Vec::new()`/`None` 初值；宏生成 `RELATIONS` 常量与 `fill_relation` 实现。
- **两阶段**：收集键（has_many 取 pk_value / belongs_to 取 `column_value(fk)`）→ 保序去重 → 每 500 一批 `SELECT cols FROM target WHERE in_col IN (?,...)` → 按外键/主键分组 → 逐实体 `fill_relation`。`in_col` 取白名单规范列名，值全走 `?`。
- **空键集零 SQL**：主表为空或外键全 NULL 时不发关联查询。

**Phase 4（2026-11-19 落地）**：递归/多层 Preload、懒加载、结果去重。

- `preload("books.comments")` 点分路径：`NOrmPreload` 新增 provided 方法 `preload_one`（封装 `apply_preload`）与 `preload_path`。派生宏为每层关联生成「收集同层子实体 → 连续切片批量递归 → 按原长度回填」代码，目标 Rust 类型在宏展开期捕获，保持每层批量语义（非 N+1）。手写 impl 走 `preload_path` 默认实现，仅单层可用。
- 路径校验：首段构造期按 `E::RELATIONS` 校验，后续段由递归层 match 逐层校验；重叠路径段级合并保留最长。
- 结果去重：`apply_preload` 按目标主键对结果行去重（保留首次）后再分组填回。
- 懒加载：`NOrmRepository::load_relation(&mut entity, name)` 支持点分，复用 `preload_path`；单实体 N+1，文档标明。

## Phase 5：软删除 / 时间戳钩子 / 自动时间（2026-11-19 落地）

- 字段标志 `#[entity(soft_delete)]` / `#[entity(created_at)]` / `#[entity(updated_at)]`，列名可用 `column=` 改写。宏生成 `NOrmSchema` 三个带默认值的角色列常量（`SOFT_DELETE_COL` / `CREATED_AT_COL` / `UPDATED_AT_COL`），并给 `NOrmRelation` 添 `soft_delete_col` 让关联查询过滤已删目标行。
- 读：`NOrmQueryBuilder::unscoped()` 跳过 `deleted_at IS NULL`（JOIN 下 `t0.deleted_at IS NULL`）；用户 WHERE 用 AND 拼接并整体加括号防 OR 抢占。单点注入 `render_where()` 覆盖 all/one/count/find_*；Preload 裸 SQL 单独注入。
- 写：`delete()` 对启用软删的实体改 UPDATE，`hard_delete()` 物理删除；`insert()` 强制 deleted_at=NULL 并注入时间；`update()` 排除 created_at、注入 updated_at、对已删行返回 0。
- 自动时间：`NOrmDateTime::now_utc()` 用 SystemTime + UTC，零新依赖、微秒为 0。MySQL 时间钩子须 `orm_tz=UTC`。

**单表 SQL 逐字节一致的承诺仅对未启用软删除的实体成立**：启用后 SELECT/COUNT 的 WHERE 追加 `deleted_at IS NULL`，`unscoped()` 可恢复旧 SQL。未启用实体（含全部既有测试实体）输出与 Phase 1-4 完全一致。

## Phase 6：批量插入 / upsert（2026-11-19 落地）

方言差异下沉到驱动层，核心 crate 保持零 DB 依赖：

```
NOrmRepository { insert_batch(&[E]) -> usize; upsert_batch(&[E]) -> usize }
NOrmDriver::upsert_sql(table, pk, update_cols) -> String   // 默认 InvalidInput，手写驱动零破坏
  SQLite: ON CONFLICT(pk) DO UPDATE SET c = excluded.c
  MySQL : ON DUPLICATE KEY UPDATE c = VALUES(c)
```

- `insert_batch`：排除主键列（依赖自增），托管列语义与 `insert` 相同（软删 NULL、时间注入同一 now）；空切片零 SQL。
- `upsert_batch`：**INSERT 写入主键列**（取 `pk_value()`）以便冲突检测，更新列排除主键/软删列/created_at、保留 updated_at；未实现 `upsert_sql` 的驱动返回 `InvalidInput`。
- 分块：单条多值 INSERT 参数不超过 `BATCH_MAX_PARAMS`(900)，按每行列数算每块行数自动分块；每块独立执行，**非原子**，需整体事务用 `transaction` 包裹。
- 驱动两处 `upsert_sql` 实现约 8 行，核心/宏零改动；MySQL 受影响行数语义特殊（新增 1 / 更新 2），见 spec/30 BT2。

## Phase 7：补齐半实现缺口（2026-11-19 落地）

修复（二）类缺口中 4 项可修复项，3 项设计取舍（时区 DST、MySQL 类型降级、JOIN 对象聚合）保持不动：

- **JOIN count 去重**：JOIN 下 `count()` 改用 `COUNT(DISTINCT t0.<pk>)`，修一对多膨胀；单表 `COUNT(*)` 不变。
- **嵌套事务**：`NOrmDriver` 加 `create_savepoint` / `rollback_to_savepoint` 默认方法（默认 `InvalidInput`，手写驱动零破坏）；Repository 用 `tx_depth` 计数，第 1 层 begin/commit/rollback、嵌套层 savepoint；SQLite `SAVEPOINT`/`ROLLBACK TO`、MySQL 同名（多 `SAVEPOINT` 关键字）。
- **JOIN 左列类型化**：`join()` 左列改为按 `E::COLUMNS` 严格校验（不再 fallback 裸标识符）；新增 `join_on::<L, T>(left_alias, on)` 支持多 JOIN 链，左列按 `L::COLUMNS` 白名单、`left_alias` 须安全标识符且由调用方保证与 JOIN 顺序一致。
- **批量写入原子化**：`insert_batch` / `upsert_batch` 在 `tx_depth == 0` 时自动包一层事务，分块全批原子；已在事务中则复用外层。驱动零改动（复用事务方法）。

契约 564 → **571 items**；新增/更新 ORM2/ORM8/ORM9/BT1/BT2 边界。核心/宏零改动（除 query/repository/driver 三文件）。

## Phase 8：serde::Deserialize（2026-12-08 落地）

实体可从 JSON 反序列化。设计要点：

- **可选 feature `serde`，默认关**：`serde = ["dep:serde"]`，保持「不用就不依赖」；下游只需 CRUD 时不引入 serde。
- **独立派生宏 `NOrmDeserialize`**：显式 `#[derive(NOrmEntity, NOrmDeserialize)]` 才生成 impl，不改变 `NOrmEntity` 行为。生成代码引用 `::nothings_orm::serde`（ORM 在 feature 开启时 re-export serde），下游无需直接依赖 serde。
- **列名映射**：`#[entity(column = "xxx")]` → `#[serde(rename = "xxx")]`，JSON 键与 DB 列名一致；关联字段（has_many/belongs_to）`#\[serde(skip)\]` 用 Default 初始化；`Option<T>` 缺失字段自动为 None。
- **核心类型手写 Deserialize**（复用 `parse`，零 chrono/time 依赖）：`NOrmDateTime`/`NOrmUtcOffset` 从 Display 格式字符串解析；`NOrmValue` 用自定义 Visitor 映射 null/bool/i64/f64/string/字节数组/日期时间字符串。
- **仅支持无泛型命名字段结构体**（与 `NOrmEntity` 一致）。
- 生成器契约只描述默认 feature 构建：`#[cfg(feature = ...)]` 的 item 与整块 mod 跳过；契约 571 → **572 items**（+ `NOrmDeserialize` 的 re-export）。

用法：`cargo test --manifest-path nothings-orm/Cargo.toml --features serde`，实体加 `#[derive(NOrmDeserialize)]` 后 `serde_json::from_str::<Entity>(..)`。

## Phase 9：async/tokio（spawn_blocking 包装，2026-12-08 落地）

**不是真异步 IO**：底层仍是同步驱动（rusqlite / mysql），把阻塞操作移出 tokio 异步工作线程，避免阻塞 runtime。同步 API 零改动。

- **可选 feature `async-tokio`（默认关）**：`tokio = ["dep:tokio"]`，底层依赖 tokio 的 `rt`（spawn_blocking）。
- **`NOrmAsyncRepository<D>`**（`async_repository.rs`）：持有 `Arc<Mutex<D>>` 而非借用，可 `Clone` 共享；`D: Send + 'static`。每个方法在 `spawn_blocking` 内短暂持锁、构造同步 `NOrmRepository` 执行。多任务共享时数据库操作**串行化**（单连接固有限制）。
- **方法集**：`insert/get/find_one/find_all/update/delete/hard_delete/insert_batch/upsert_batch`；`query::<E,F,T>(closure)` 闭包式查询（闭包在阻塞线程拿到同步 `NOrmQueryBuilder`，可自由组合条件/JOIN/预加载并调终结方法）；`transaction(closure)` 闭包式事务（含嵌套 savepoint，语义同同步）。实体/闭包须 `Send + 'static`，返回值须 `Send`。
- **驱动要求**：仅 `D: Send`（两内置驱动均满足，测试有编译期断言）。新增独立异步驱动无需改核心 trait。
- **契约 572 → 586 items**（+14：`NOrmAsyncRepository` 与 13 个方法）；struct 标注 AS1（需 feature、非真异步 IO、串行化）。

用法：开启 `async-tokio` feature，`let repo = NOrmAsyncRepository::new(driver); repo.insert(e).await?;`，`#[tokio::test]` 下运行。

## 明确不做（YAGNI）

真异步 IO（当前 `async-tokio` feature 只是 spawn_blocking 包装，见 Phase 9）；workspace；Cargo features（例外：`serde` 与 `async-tokio` 两个可选 feature，见 Phase 8/9）；新公开错误类型；thiserror / anyhow；Postgres 驱动；Migration 实现（SQL JOIN、递归 Preload 与时间戳钩子已实现，见 Phase 2/3/4/5）；trybuild；连接池、缓存、复合主键、UUID 主键、SQL 日志、metrics；改 C-ABI（仓库已移除 wasm 导出层）；`cargo fmt`；新增 CI / Dockerfile / examples / Makefile。

MySQL 驱动已于 2026-11-18 作为独立 crate `nothings-orm-mysql` 落地，核心 / 宏 / SQLite 驱动零改动，设计见 `spec/51-mysql-driver-design.md`；本 spec 的 Phase 1 范围与验收基线不变。

## 测试计划

| 层次 | 位置 | 做法 |
| --- | --- | --- |
| 核心纯逻辑 | `nothings-orm/src/*` 内 `#[cfg(test)]` | 假 NOrmDriver 记录 SQL / 返回 canned `NOrmOwnedRow`，零 DB |
| 宏展开成功 | `nothings-orm/tests/entity.rs` | 断言 `NOrmSchema::TABLE/COLUMNS/RELATIONS`、`from_row`、`pk_value`、`fill_relation` |
| 关联预加载 | `nothings-orm/src/query.rs` 单测 + `nothings-orm-sqlite/tests/preload.rs` / `nothings-orm-mysql/tests/preload.rs` | 精确两阶段 SQL、500 分块、空键集、NULL 外键、has_many/belongs_to |
| SQLite 内存 | `nothings-orm-sqlite/tests/crud.rs` | CRUD / NOrmQueryBuilder / 事务 / 约束冲突 / 类型不匹配 / 0 行更新 |
| 真实文件 | `nothings-orm-sqlite/tests/file_db.rs` | `tempfile` 临时库，关闭重开验证持久性 |
| 宏展开失败 | 不引入 trybuild | 固定 `compile_error!` 文案 + README 反例 |

## 验收标准

```bash
cargo test && cargo clippy --all-targets && cargo doc --no-deps    # 根基线不变：299 单测 + 21 doctest（1 ignored）
cargo test --manifest-path nothings-orm/Cargo.toml
cargo test --manifest-path nothings-orm-sqlite/Cargo.toml
cargo test --manifest-path nothings-macros/Cargo.toml
cargo tree | grep -iE 'rusqlite|sqlite|nothings[-_]orm'            # 期望为空
python3 docs/ai/tools/gen_api_index.py && python3 docs/ai/tools/gen_api_index.py --check
```

文档同步清单见 `40-development-workflow.md` 场景 F（实现时新增）。`gen_api_index.py` 需 6 处改造：多源根、模块名前缀、native-only 判定（现在所有 crate 都 native，判定逻辑可保留备用）、ANNOTATIONS、`const/async fn` 正则、`strip_literals`、宏生成盲区声明、`source_roots` 输出。

## 实现记录

- **NOrmEntity trait 增加了 `column_value(&self, name)`**：设计阶段只列了 `from_row` / `pk_value`。落地时 NOrmRepository 的 `insert` / `update` 需要按列名取实体值，若做成旁支 `ColumnValues` trait 会多一层间接且要宏生成两个 impl，直接扩展 `NOrmEntity` 更干净。这是设计外新增的公开方法。
- **`NOrmToValue` 也实现给了 `NOrmValue` 与 `&str`**：`NOrmRepository::get/find_one` 直接接收 `NOrmValue` 主键，需 `NOrmValue: NOrmToValue`；`r#where` 传字符串字面量是高频用法，需 `&str: NOrmToValue`。两者都是落地时暴露的需求。
- **列名校验的错误延后**：`r#where` / `order_by` 返回 `&mut Self`（链式风格），无法即时返回 `Result`。实现把非法列名记为哨兵字符串，`all()` / `one()` / `count()` 时统一转 `InvalidInput`。调用方要注意错误不在构造点抛出（已登记为 `spec/30` 的 ORM1）。
- **rusqlite 错误码变体与预期不同**：`ErrorCode` 没有 `CantOpen` / `InvalidColumnName` 等变体，实际是 `CannotOpen` / `ApiMisuse` 等；按源码定义的枚举重写了映射表。
- **orphan rule 避开方式**：不能给外部类型 `NOrmValue` 实现外部 trait `rusqlite::ToSql`。驱动 crate 改为把 `NOrmValue` 映射成本地函数 `to_sql` 返回的 `rusqlite::types::NOrmValue`，再交给 `params_from_iter`。
- **raw identifier 解析**：`gen_api_index.py` 初版把 `r#where` 解析成 `r`，已修 fn 正则支持 `r#` 前缀；这是生成器第一次遇到 raw identifier。
- **基线变化**：实现期间工作区的 wasm 支持被外部改动移除（删 `wasm_exports`、`cdylib`、wasm 依赖），根基线 304 → 299 单测、契约 389 → 376 items。本 spec 与计划文件已按新基线改写，wasm 双目标验收项作废。
- **验证结果**：根 299 单测 + 21 doctest（1 ignored）通过；nothings-orm 8 测、nothings-orm-sqlite 10 测通过；契约 456 items，生成器 `--check` 返回 0；根 `cargo tree` 无 sqlite/orm 依赖。

### 2026-11-18 WHERE 条件增强（AST 化）

- `conditions: Vec<String> + params: Vec<NOrmValue>` 替换为 `where_: Option<NOrmCondition<E>>`；参数由渲染期按 `?` 遍历顺序收集，从结构上保证占位符与参数一一对应。
- 新增 `condition` 模块：`NOrmOperator` 枚举（12 个运算符）、`NOrmCondition<E>` 条件树（比较叶子 + AND/OR/NOT/Group），构造期校验列名并把结果内嵌到节点。旧的哨兵字符串被节点内 `Result` 取代，延后报错语义（ORM1）不变，但错误文本不再带 `__invalid_column__:` 内部前缀。
- 链式入口追加 `and_where` / `or_where` / `not_where` / `where_op` / `or_where_op` / `where_condition` / `or_where_condition` / `not_where_condition`。连接语义为**左折叠**：调用顺序决定结合顺序，渲染期用最小括号（`OR=1 < AND=2`）忠实还原；`where_condition` 不强制包 Group，避免多余括号。
- `build_select` 与 `count` 两处重复的 `join(" AND ")` 合并为单一 `render_where()`，保证 `all()` 与 `count()` 的条件完全一致。
- 驱动 crate 零改动——`NOrmDriver::query(&str, &[NOrmValue])` 只绑定参数；新增核心单测用假 NOrmDriver 精确断言 SQL，SQLite/MySQL 各加条件集成测试。
