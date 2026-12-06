# mhpigeon P0（骨架+消息闭环）实现计划

> **面向 AI 代理的工作者：** 必需子技能：使用 subagent-driven-development 技能逐任务实现此计划。步骤使用复选框（`- [ ]`）语法跟踪进度。
> 上游规格：workspace 根 `mhpigeon-spec.md`（v0.2，已终审）。本计划覆盖其 §7 P0 全部出口条件。

**目标：** 可运行的 `mhpigeon serve`：建群/入群/发信/拉信/ack/状态/doctor 全链路，测试全绿且**一切测试执行出本机**（VM 内跑）。

**架构：** 单二进制（axum HTTP server + clap CLI）+ 单 SQLite 库（rusqlite bundled，单写者 by design）。分层：`store`（纯 sql 逻辑，注入 clock）→ `http`（axum 路由+secret 鉴权）→ `main`。迁移=内嵌 SQL + PRAGMA user_version 版本。P0 只做 server 与集成测试，CLI 只留 serve/doctor 两命令。

**技术栈：** Rust 2021、tokio 1、axum 0.8、rusqlite 0.32(bundled)、serde/serde_json、clap 4(derive)、sha2 0.10、tracing+tracing-subscriber、rand 0.8。测试：cargo test（单元 src 内 + 集成 tests/）。

**执行环境纪律（每个任务都适用）：**
- 本机只做：编辑、`cargo check`、`cargo clippy --all-targets -- -D warnings`（静态）。
- **一切 `cargo test` 经 `./vrun.sh` 在 `pigeon-test` VM 执行**（vrun.sh 见任务 1；VM 未就绪先做任务 0）。
- commit 前必过三连：本机 check+clippy 干净 && vrun.sh 全绿。commit 到 `feat/p0` 分支。

---

## 文件布局（创建顺序即任务顺序）

```
mhpigeon/
├── Cargo.toml               # 单一 package，bin+lib 同体（src/lib.rs + src/main.rs）
├── .gitignore               # /target  /.pigeon-test/
├── vrun.sh                  # 门禁：同步源码→VM 内 cargo test→回摘要
├── docs/DECISIONS.md        # 决策日志（一事件一行）
├── src/
│   ├── lib.rs               # 模块挂载：clock/error/db/store/http/state/doctor
│   ├── main.rs              # clap：serve(--db --listen) / doctor(--db [--json])
│   ├── clock.rs             # Clock trait + SystemClock + MockClock(test)
│   ├── error.rs             # ApiError：稳定错误码字符串 + HTTP status 映射
│   ├── state.rs             # AppState { db: Arc<tokio::sync::Mutex<Connection>> , clock }
│   ├── db/mod.rs            # open() + migrate()（迁移前热备）+ PRAGMA user_version
│   ├── db/migrations/001_init.sql
│   ├── store/mod.rs         # 挂载 groups/members/messages + settings 读写
│   ├── store/groups.rs      # create_group / get_group
│   ├── store/members.rs     # join / auth / heartbeat / name UNIQUE
│   ├── store/messages.rs    # send / poll(位点+DM 可见性+限额) / ack
│   ├── http/mod.rs          # router() 组装 + json 错误映射
│   ├── http/auth.rs         # extractor：X-Pigeon-Group + X-Pigeon-Secret → MemberCtx
│   ├── http/routes.rs       # 7 个 handler（见任务 8）
│   └── doctor.rs            # integrity_check / user_version / 端口探测
└── tests/
    ├── common/mod.rs        # 起服务：随机端口 + tempdir 库 + MockClock
    └── scenarios/two_member_chat.rs   # P0 验收场景（真 HTTP 进程内）
```

---

## 任务 0：测试 VM 就绪（运维步骤，控制者本人执行，非子代理任务）

- [ ] 步骤 1：启动 `pigeon-test` VM 并取 IP：`lume start pigeon-test`（提权），`lume ls` 拿到 IP（NAT 段 192.168.64.x）
- [ ] 步骤 2：注公钥（一次性）：`cd ../pigeon-lab && expect expect_ssh_copy.exp <IP>`；`ssh -o UserKnownHostsFile=known_hosts lume@<IP> "echo ssh-ok"` 通过
- [ ] 步骤 3：`vmsh refresh` 更新 hosts.conf；`vmsh test "rustc --version"` 若无 Rust → `bash provision.sh | tee provision-test.log`（约 3 分钟，rsproxy 镜像）
- [ ] 步骤 4：验收：`vmsh test "cargo --version && git --version"` 全部输出版本号

## 任务 1：工程骨架 + vrun.sh 门禁

**文件：** 创建 `Cargo.toml`、`.gitignore`、`src/lib.rs`、`src/main.rs`、`src/clock.rs`（占位空实现，任务 2 填）、`vrun.sh`

- [ ] **步骤 1：Cargo.toml**（版本钉死，新依赖一律走 ARCHITECTURE 白名单流程——P0 全在下列清单内）

```toml
[package]
name = "mhpigeon"
version = "0.1.0"
edition = "2021"

[dependencies]
tokio = { version = "1", features = ["rt-multi-thread", "macros", "net", "signal", "time", "sync"] }
axum = "0.8"
rusqlite = { version = "0.32", features = ["bundled"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
clap = { version = "4", features = ["derive"] }
sha2 = "0.10"
rand = "0.8"
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter"] }
tracing-appender = "0.2"

[dev-dependencies]
tempfile = "3"
```

- [ ] **步骤 2：`.gitignore`** = `/target` 与 `/.pigeon-test/` 两行
- [ ] **步骤 3：`src/lib.rs`** = 模块声明（clock/error/db/store/state/http/doctor，先各建空 rs 文件使 check 通过；main.rs 先 `fn main() {}`）+ 一个烟测证明流水线通：

```rust
#[cfg(test)]
mod smoke {
    #[test]
    fn pipeline_smoke() { assert_eq!(1 + 1, 2); } // 任务1=流水线验证，非生产逻辑
}
```

- [ ] **步骤 4：`vrun.sh`**（可执行；目标 VM 名默认 test，可 `VM=node2 ./vrun.sh` 覆盖）

```bash
#!/usr/bin/env bash
# 门禁：本机禁跑测试。同步源码→VM 内增量 cargo test→宿主只回摘要。
set -euo pipefail
VM="${VM:-test}"
LAB="$(cd "$(dirname "$0")/.." && pwd)/pigeon-lab"
RSYNC_RSH="ssh -o UserKnownHostsFile=$LAB/known_hosts -o BatchMode=yes"
rsync -a --delete -e "$RSYNC_RSH" --exclude .git --exclude target --exclude '*.log' \
  "$(dirname "$0")/" "lume@$($LAB/vmsh ip "$VM" 2>/dev/null || cat "$LAB/hosts.conf" | awk -v k="$VM" '$1==k{print $2}')":pigeon/
$LAB/vmsh "$VM" "cd pigeon && cargo test 2>&1" | tail -n 40
```

（实现注：`vmsh` 需支持 `vmsh ip <name>` 子命令查 hosts.conf——任务 1 顺带给 vmsh 加 6 行；hosts.conf 行格式 `<name> <ip>`。vrun.sh 内 awk 为兜底。）
- [ ] **步骤 5：流水线验收**：本机 `cargo check` 零错 + 本机 `cargo clippy --all-targets -- -D warnings` 零警 + `./vrun.sh` 输出 `test result: ok. 1 passed`
- [ ] **步骤 6：Commit** `git add -A && git commit -m "chore: cargo skeleton + vrun.sh gate (test runs off-host)"`

## 任务 2：clock 模块（时间唯一入口）

**文件：** 修改 `src/clock.rs`；测试内嵌同文件 `#[cfg(test)]`

- [ ] **步骤 1：编写失败的测试**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mock_clock_starts_at_epoch_ms_and_advances() {
        let c = MockClock::new(1000);
        assert_eq!(c.now_ms(), 1000);
        c.set(2500);
        assert_eq!(c.now_ms(), 2500);
        c.advance(500);
        assert_eq!(c.now_ms(), 3000);
    }
    #[test]
    fn system_clock_monotonic_nonzero() {
        let c = SystemClock;
        assert!(c.now_ms() > 0);
        let a = c.now_ms(); assert!(c.now_ms() >= a);
    }
}
```

- [ ] **步骤 2：`./vrun.sh` 验证失败**（FAIL：cannot find trait `Clock`）
- [ ] **步骤 3：最少实现**

```rust
use std::time::{SystemTime, UNIX_EPOCH};
pub trait Clock: Send + Sync { fn now_ms(&self) -> u64; }
pub struct SystemClock;
impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
    }
}
#[cfg(any(test, feature = "test-util"))]
pub struct MockClock(std::sync::atomic::AtomicU64);
#[cfg(any(test, feature = "test-util"))]
impl MockClock {
    pub fn new(ms: u64) -> Self { Self(ms.into()) }
    pub fn set(&self, ms: u64) { self.0.store(ms, std::sync::atomic::Ordering::SeqCst); }
    pub fn advance(&self, d: u64) { self.0.fetch_add(d, std::sync::atomic::Ordering::SeqCst); }
}
#[cfg(any(test, feature = "test-util"))]
impl Clock for MockClock {
    fn now_ms(&self) -> u64 { self.0.load(std::sync::atomic::Ordering::SeqCst) }
}
```

（MockClock 供 tests/ 集成测试用——同时给 Cargo.toml 加 `[features] test-util = []`。）
- [ ] **步骤 4：`./vrun.sh` 验证通过**（3 passed）
- [ ] **步骤 5：Commit** `git commit -am "feat: clock module, single time source + MockClock"`

## 任务 3：错误码（稳定字符串 = API 契约）

**文件：** 修改 `src/error.rs`

- [ ] **步骤 1：编写失败的测试**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codes_are_stable_strings() {
        assert_eq!(ApiError::GroupNotFound.code(), "group_not_found");
        assert_eq!(ApiError::MemberSecretInvalid.code(), "member_secret_invalid");
        assert_eq!(ApiError::NameTaken.code(), "name_taken");
        assert_eq!(ApiError::InviteInvalid.code(), "invite_invalid");
        assert_eq!(ApiError::LeaseHeld.code(), "lease_held");          // P1 用，码先定
        assert_eq!(ApiError::SlotTaken.code(), "slot_taken");
        assert_eq!(ApiError::RateLimited.code(), "rate_limited");
        assert_eq!(ApiError::MessageTooLarge.code(), "message_too_large");
        assert_eq!(ApiError::MessageTooLarge.status(), 400);
        assert_eq!(ApiError::MemberSecretInvalid.status(), 401);
        assert_eq!(ApiError::GroupNotFound.status(), 404);
        assert_eq!(ApiError::LeaseHeld.status(), 409);
        assert_eq!(ApiError::RateLimited.status(), 429);
    }
}
```

- [ ] **步骤 2：`./vrun.sh` 验证失败**（cannot find `ApiError`）
- [ ] **步骤 3：实现**（enum + code()/status() + `IntoResponse`：JSON `{"error":"<code>"}`）

```rust
use axum::response::IntoResponse;
#[derive(Debug)]
pub enum ApiError {
    GroupNotFound, MemberSecretInvalid, InviteInvalid, NameTaken,
    LeaseHeld, SlotTaken, RateLimited, MessageTooLarge, Db(String),
}
impl ApiError {
    pub fn code(&self) -> &'static str {
        match self { Self::GroupNotFound=>"group_not_found", Self::MemberSecretInvalid=>"member_secret_invalid",
            Self::InviteInvalid=>"invite_invalid", Self::NameTaken=>"name_taken", Self::LeaseHeld=>"lease_held",
            Self::SlotTaken=>"slot_taken", Self::RateLimited=>"rate_limited",
            Self::MessageTooLarge=>"message_too_large", Self::Db(_)=>"db_error" } }
    pub fn status(&self) -> u16 {
        match self { Self::MemberSecretInvalid|Self::InviteInvalid=>401, Self::GroupNotFound=>404,
            Self::LeaseHeld|Self::SlotTaken|Self::NameTaken=>409, Self::RateLimited=>429,
            Self::MessageTooLarge=>400, Self::Db(_)=>500 } }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> axum::response::Response {
        let st = self.status();
        (axum::http::StatusCode::from_u16(st).unwrap(),
         axum::Json(serde_json::json!({"error": self.code()}))).into_response()
    }
}
impl From<rusqlite::Error> for ApiError { fn from(e: rusqlite::Error) -> Self { Self::Db(e.to_string()) } }
pub type ApiResult<T> = Result<T, ApiError>;
```

- [ ] **步骤 4：`./vrun.sh` 验证通过**（error.rs 测试 5 断言全过；lib.rs 已挂 `pub mod error;`）
- [ ] **步骤 5：Commit** `"feat: stable stringified error codes + IntoResponse"`

## 任务 4：db 打开 + 迁移框架（版本=PRAGMA user_version）

**文件：** 创建 `src/db/mod.rs`、`src/db/migrations/001_init.sql`；测试在 `src/db/mod.rs` 内嵌

> DECISIONS.md 记一行：spec "schema_version 单行表" 以 `PRAGMA user_version` 实现（少一表、SQLite 惯用法、语义等价）。

- [ ] **步骤 1：001_init.sql**（P0 表全量；P1 表到 P1 加 002）

```sql
CREATE TABLE groups(
  id TEXT PRIMARY KEY, name TEXT NOT NULL, invite_token TEXT NOT NULL UNIQUE,
  created_at INTEGER NOT NULL);
CREATE TABLE members(
  id INTEGER PRIMARY KEY AUTOINCREMENT, group_id TEXT NOT NULL REFERENCES groups(id),
  name TEXT NOT NULL, kind TEXT NOT NULL CHECK(kind IN ('human','agent')),
  secret_hash TEXT NOT NULL, last_seen_at INTEGER, notify_url TEXT,
  created_at INTEGER NOT NULL, UNIQUE(group_id, name));
CREATE TABLE messages(
  id INTEGER PRIMARY KEY AUTOINCREMENT, group_id TEXT NOT NULL,
  from_member_id INTEGER NOT NULL, to_member_id INTEGER NULL,
  target_group TEXT NULL, level INTEGER NOT NULL DEFAULT 0,
  body TEXT NOT NULL, created_at INTEGER NOT NULL,
  delivered_at INTEGER NULL, acked_at INTEGER NULL);
CREATE INDEX idx_msg_group ON messages(group_id, id);
CREATE TABLE cursors(member_id INTEGER NOT NULL, group_id TEXT NOT NULL,
  last_msg_id INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(member_id, group_id));
CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
INSERT INTO settings VALUES('message_max_bytes','65536');
INSERT INTO settings VALUES('rate_limit_per_min','60');
INSERT INTO settings VALUES('retention_days','0');
```

- [ ] **步骤 2：编写失败的测试**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_db_migrates_to_v1() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(&dir.path().join("db.sqlite")).unwrap();
        assert_eq!(user_version(&conn).unwrap(), 1);
        open(&dir.path().join("db.sqlite")).unwrap(); // 二次打开幂等
        assert_eq!(user_version(&open(&dir.path().join("db.sqlite")).unwrap()).unwrap(), 1);
    }
    #[test]
    fn corrupt_db_fails_loudly() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("db.sqlite");
        std::fs::write(&p, b"not a sqlite file at all").unwrap();
        assert!(open(&p).is_err());
    }
}
```

- [ ] **步骤 3：`./vrun.sh` 验证失败**（cannot find `open`）
- [ ] **步骤 4：实现 src/db/mod.rs**

```rust
pub fn user_version(conn: &rusqlite::Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
}
pub fn open(path: &std::path::Path) -> anyhow_free::Result<rusqlite::Connection> { // 用 rusqlite::Result
    let conn = rusqlite::Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    migrate(&conn)?;
    Ok(conn)
}
fn migrate(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    // 迁移文件升序；v>0 时说明是既有库 → 先热备再迁移（spec M4：迁移前自动热备）
    const MIG_1: &str = include_str!("migrations/001_init.sql");
    let cur = user_version(conn)?;
    if cur == 0 { conn.execute_batch(MIG_1)?; conn.pragma_update(None, "user_version", 1)?; }
    Ok(())
}
```

（热备实现：`open()` 里 `if path.exists() { 先读 user_version；若 <1 且有数据 → std::fs::copy 成 `<path>.bak-pre1` }`——001 为首版，P0 期间库都是新建，热备逻辑写全但仅在"库存在且 user_version=0"分支触发；测试 `backup_created_before_first_migrate` 先建 v0 库（手工 CREATE 一行数据）再 open，断言 `.bak-pre1` 存在。）
- [ ] **步骤 5：`./vrun.sh` 全绿**（含热备测试共 3 个 db 测试）
- [ ] **步骤 6：Commit** `"feat: db open + embedded migration (user_version) + pre-migration hot backup"`

## 任务 5：store/groups（建群/查群）

**文件：** 创建 `src/store/mod.rs`（挂 `pub mod groups; pub mod members; pub mod messages;` + `pub(crate) fn setting_i64(conn,&str)->i64`）、`src/store/groups.rs`

- [ ] **步骤 1：编写失败的测试**（`src/store/groups.rs` 内嵌）

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::MockClock;
    fn conn() -> rusqlite::Connection {
        let d = tempfile::tempdir().unwrap();
        std::mem::forget(d); // 测试期临时目录不回收（进程退出由 OS 清理）
        crate::db::open(&d.path().join("t.sqlite")).unwrap()
    }
    #[test]
    fn create_group_returns_id_and_32hex_invite() {
        let c = conn(); let g = create_group(&c, "客厅", &MockClock::new(1000)).unwrap();
        assert!(!g.id.is_empty());
        assert_eq!(g.invite_token.len(), 32);
        assert!(g.invite_token.chars().all(|h| h.is_ascii_hexdigit()));
        assert_eq!(g.name, "客厅");
    }
    #[test]
    fn get_group_roundtrip_and_miss() {
        let c = conn(); let g = create_group(&c, "g1", &MockClock::new(1)).unwrap();
        assert_eq!(get_group(&c, &g.id).unwrap().unwrap().id, g.id);
        assert!(get_group(&c, "nope").unwrap().is_none());
    }
}
```

- [ ] **步骤 2：`./vrun.sh` 验证失败**（cannot find function `create_group`）
- [ ] **步骤 3：实现**——`rand::rng()` 生成 16 随机字节 → hex 编码；id 同法 8 字节 hex；INSERT 全列；`get_group` SELECT 单行。签名钉死：

```rust
use crate::clock::Clock;
#[derive(Debug, Clone)]
pub struct Group { pub id: String, pub name: String, pub invite_token: String }
pub fn create_group(conn: &rusqlite::Connection, name: &str, clock: &dyn Clock) -> rusqlite::Result<Group> { /* 生成 id/invite → INSERT → 返回 */ # 实现按 30 行内 }
pub fn get_group(conn: &rusqlite::Connection, id: &str) -> rusqlite::Result<Option<Group>> { /* SELECT */ }
pub fn get_group_by_invite(conn: &rusqlite::Connection, invite: &str) -> rusqlite::Result<Option<Group>> { /* SELECT WHERE invite_token */ }
```

- [ ] **步骤 4：`./vrun.sh` 通过**（2 passed）
- [ ] **步骤 5：Commit** `"feat: store groups (create/get/by_invite)"`

## 任务 6：store/members（入群/鉴权/心跳/重名）

**文件：** 创建 `src/store/members.rs`

- [ ] **步骤 1：编写失败的测试**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{clock::MockClock, store::groups::create_group};
    fn g() -> (rusqlite::Connection, String) { // 返回 (conn, invite_token)
        let d = tempfile::tempdir().unwrap(); std::mem::forget(d);
        let c = crate::db::open(&d.path().join("t.sqlite")).unwrap();
        (c, create_group(&c, "g", &MockClock::new(0)).unwrap().invite_token)
    }
    #[test]
    fn join_returns_secret_once_and_auth_ok() {
        let (c, inv) = g();
        let (m, secret) = join(&c, &inv, "alice", "agent", &MockClock::new(10)).unwrap();
        assert_eq!(secret.len(), 64);
        assert_ne!(secret, m.secret_hash); // 库内只存 hash
        auth(&c, &m.group_id, m.id, &secret).unwrap();
        assert!(auth(&c, &m.group_id, m.id, "wrong").is_err());
    }
    #[test]
    fn join_bad_invite_is_invite_invalid() {
        let (c, _inv) = g();
        let e = join(&c, "bad-invite", "x", "agent", &MockClock::new(0)).unwrap_err();
        assert_eq!(e.code(), "invite_invalid");
    }
    #[test]
    fn duplicate_name_is_name_taken() {
        let (c, inv) = g();
        join(&c, &inv, "bob", "human", &MockClock::new(0)).unwrap();
        let e = join(&c, &inv, "bob", "agent", &MockClock::new(1)).unwrap_err();
        assert_eq!(e.code(), "name_taken");
    }
    #[test]
    fn heartbeat_updates_last_seen() {
        let (c, inv) = g();
        let (m, _) = join(&c, &inv, "carol", "agent", &MockClock::new(100)).unwrap();
        heartbeat(&c, m.id, &MockClock::new(5000)).unwrap();
        assert_eq!(list_members(&c, &m.group_id).unwrap()[0].last_seen_at, Some(5000));
    }
}
```

（join 按 invite 定位群——HTTP 面 join 只需 invite，无需先知道 group_id；返回的 Member.group_id 供后续 auth/list 使用。）
- [ ] **步骤 2：`./vrun.sh` 验证失败**
- [ ] **步骤 3：实现**——`join(conn, invite, name, kind, clock) -> ApiResult<(Member, String)>`：按 invite 找群（miss→InviteInvalid）；secret=rand 32B hex，`secret_hash=hex(sha2(secret))`；UNIQUE 冲突→NameTaken。`auth`：取 hash 常数时间比对（`constant_time_eq` 手写 6 行循环，不引 crate）。`heartbeat` UPDATE last_seen_at=clock。`list_members` SELECT 全员。签名钉死：

```rust
#[derive(Debug, Clone)]
pub struct Member { pub id: i64, pub group_id: String, pub name: String,
    pub kind: String, pub secret_hash: String, pub last_seen_at: Option<i64> }
pub fn join(conn: &rusqlite::Connection, invite: &str, name: &str, kind: &str,
            clock: &dyn Clock) -> ApiResult<(Member, String)>;
pub fn auth(conn: &rusqlite::Connection, group_id: &str, member_id: i64, secret: &str) -> ApiResult<()>;
pub fn heartbeat(conn: &rusqlite::Connection, member_id: i64, clock: &dyn Clock) -> rusqlite::Result<()>;
pub fn list_members(conn: &rusqlite::Connection, group_id: &str) -> rusqlite::Result<Vec<Member>>;
pub fn get_member(conn: &rusqlite::Connection, member_id: i64) -> rusqlite::Result<Member>;
pub fn member_group(conn: &rusqlite::Connection, member_id: i64) -> rusqlite::Result<String>;
```

- [ ] **步骤 4：`./vrun.sh` 通过**（4 passed）
- [ ] **步骤 5：Commit** `"feat: store members (join/auth/heartbeat/list, sha2 secret hashing)"`

## 任务 7：store/messages（发送/拉取位点/DM 可见性/ack/限额）——P0 核心纪律

**文件：** 创建 `src/store/messages.rs`

- [ ] **步骤 1：编写失败的测试**（每条纪律一个测试）

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{clock::MockClock, store::groups::create_group, store::members::join};
    fn setup() -> (rusqlite::Connection, String, MockClock) {
        let d = tempfile::tempdir().unwrap(); std::mem::forget(d);
        let c = crate::db::open(&d.path().join("t.sqlite")).unwrap();
        (c, create_group(&c, "g", &MockClock::new(0)).unwrap().invite_token, MockClock::new(1000))
    }
    fn member(c: &rusqlite::Connection, inv: &str, n: &str, ck: &MockClock) -> i64 {
        join(c, inv, n, "agent", ck).unwrap().0.id
    }
}
```

测试辅助 `setup()/member()` 供任务 7 全部测试共用。测试体**一律按下方"最终测试清单"配钉死签名撰写**（共 8 个，不存在任何示意代码）。

**钉死签名（所有任务 7 代码以此为准）：**

```rust
#[derive(Debug, Clone)]
pub struct Message { pub id: i64, pub group_id: String, pub from_member_id: i64,
    pub to_member_id: Option<i64>, pub level: i64, pub body: String, pub created_at: i64,
    pub acked_at: Option<i64> }
pub fn send(conn: &rusqlite::Connection, from: i64, to: Option<i64>, level: i64,
            body: String, clock: &dyn Clock) -> ApiResult<Message>;
pub fn poll(conn: &rusqlite::Connection, group_id: &str, member_id: i64,
            ack: bool, clock: &dyn Clock) -> ApiResult<Vec<Message>>;
pub fn ack_one(conn: &rusqlite::Connection, group_id: &str, member_id: i64,
               msg_id: i64, clock: &dyn Clock) -> ApiResult<()>;
pub fn unread_count(conn: &rusqlite::Connection, group_id: &str, member_id: i64)
    -> rusqlite::Result<i64>;
```

（`send` 由调用方（http/auth 层）保证 `from` 已通过鉴权且 `from/to/group` 一致——store 层从 `from` 反查 group_id（`member_group(conn, from)`，任务 6 在 members.rs 加 `pub fn member_group(conn, id) -> rusqlite::Result<String>`），防跨群伪造。）

**最终测试清单（实现者写全，每个断言用钉死签名）：**
1. `broadcast_poll_advances_and_second_poll_empty`：A→广播；B `poll(ack=true)` 见 1 条；再 poll 空；A 自己 poll 也能看到广播（群聊可见）；B `poll(ack=false)` 不推进（连拉两次都有）。
2. `dm_visible_only_to_participants`：A→B 私聊；B poll 见；C poll **空**；A poll 见（发方可见自己的）。
3. `cursor_monotonic_no_redelivery`（不变量 INV01）：poll ack 后新消息 send 再 poll 只得新的。
4. `dm_rejects_unknown_recipient`：to=9999（不存在）→ `group_not_found`？——错，应 `member_secret_invalid`？都不是：**新增错误码 `member_not_found`(404)** 并补进 error.rs 测试表（实现者同步改 error.rs+测试）。
5. `oversize_body_is_message_too_large`：body 65537 字节 → `message_too_large`（settings 读 max）。
6. `rate_limit_60_per_min_then_recovery`（时钟注入）：循环 send 60 条成功；第 61 条 → `rate_limited`；`ck.advance(61_000)` 后再 send 成功。
7. `level_values_passthrough`：level=2 存 2、poll 回 2。
8. `ack_one_sets_acked_at`：B 对 A 的 block 消息 `ack_one` → `acked_at=Some(now)`；`unread_count` 正确（>cursor 可见数）。

- [ ] **步骤 2：`./vrun.sh` 验证失败**（8 测试全红）
- [ ] **步骤 3：实现要点**——`send`：尺寸检查（`setting_i64(message_max_bytes)`，`body.len()`）→ 限额检查（`COUNT(*) WHERE from_member_id=? AND created_at>=now-60000`）→ 收件人存在检查 → INSERT(created_at=clock.now_ms() as i64)。`poll`：`SELECT ... WHERE group_id=? AND id > cursor AND (to_member_id IS NULL OR to_member_id=?m OR from_member_id=?m) ORDER BY id`；ack=true 时 UPDATE cursors（`INSERT ... ON CONFLICT DO UPDATE SET last_msg_id=MAX(last_msg_id, ?)`——**单调只进不退**【不变量】）。`unread_count`：同 WHERE 条件 COUNT id>cursor。
- [ ] **步骤 4：`./vrun.sh` 全绿**（8 passed + 之前全过）
- [ ] **步骤 5：Commit** `"feat: store messages — cursor monotonic, DM visibility, size+rate limits, ack"`

## 任务 8：HTTP 层（router + 鉴权 helper + 7 端点）

**文件：** 创建 `src/state.rs`、`src/http/mod.rs`、`src/http/auth.rs`、`src/http/routes.rs`；dev-dependencies 加 `ureq = "2"`；Cargo.toml `[features] test-util = []`（若任务 2 未加则补）

> 鉴权形态钉死：不用 FromRequestParts 魔法（axum path params 不在 extensions），用显式 helper——每个认证端点第一行调用。HTTP 面行为（401/404 等）由任务 10 场景测试经真 HTTP 验证，本任务不写 http 单测。

- [ ] **步骤 1：state.rs**

```rust
use std::sync::Arc;
use crate::clock::Clock;
pub struct AppState {
    pub db: Arc<tokio::sync::Mutex<rusqlite::Connection>>,
    pub clock: Arc<dyn Clock>,
}
```

- [ ] **步骤 2：http/auth.rs**

```rust
use axum::extract::ConnectInfo; // 不需要；仅记录
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
pub struct MemberCtx { pub id: i64, pub group_id: String, pub name: String }
/// 认证 + 顺手心跳（last_seen=now）。缺任一 header → member_secret_invalid(401)。
pub async fn authenticate(state: &AppState, group_id: &str,
    headers: &axum::http::HeaderMap) -> ApiResult<MemberCtx> {
    let mid = headers.get("x-pigeon-member").and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<i64>().ok()).ok_or(ApiError::MemberSecretInvalid)?;
    let secret = headers.get("x-pigeon-secret").and_then(|v| v.to_str().ok())
        .ok_or(ApiError::MemberSecretInvalid)?;
    let mut db = state.db.lock().await;
    crate::store::members::auth(&mut db, group_id, mid, secret)?;
    crate::store::members::heartbeat(&mut db, mid, state.clock.as_ref())?;
    let m = crate::store::members::get_member(&mut db, mid)?; // 任务6补 get_member
    Ok(MemberCtx { id: mid, group_id: group_id.into(), name: m.name })
}
```

- [ ] **步骤 3：http/routes.rs 七端点（路径/方法/状态码/体钉死）**

```
GET  /healthz                              → 200 {"ok":true}
POST /v1/groups            {name}          → 201 {"group_id","invite_token"}
POST /v1/groups/:gid/join  {name,kind,invite} → 201 {"member_id","secret"}
     // invite 定位群（get_group_by_invite）；命中群 id != :gid → 404 group_not_found；
     // kind ∉ {human,agent} → 401 invite_invalid（P0 宽松校验，P3 收紧）
POST /v1/groups/:gid/messages  auth  {to?,level?,body} → 201 {"message_id"}
     // level 缺省 0；to 缺省 None（广播）；from=ctx.id
GET  /v1/groups/:gid/messages  auth  ?ack(bool 缺省 true) → 200 {"messages":[…]}
     // 消息对象字段：id/from/to/level/body/created_at（JSON 键名即此）
POST /v1/groups/:gid/acks      auth  {message_id} → 200 {"ok":true}
GET  /v1/groups/:gid/status    auth → 200 {"members":[{id,name,kind,online,unread}]}
     // online = last_seen_at >= now-90_000；unread = unread_count()
```

handler 通用形：`async fn x(State(st): State<AppState>, Path(gid): Path<String>,
headers: HeaderMap, Json(body): Json<Req>) -> Result<(StatusCode, Json<Resp>), ApiError>`。
`router(state) -> Router` 挂全部路由（http/mod.rs）。JSON 反序列化失败 axum 默认 422→可接受（非稳定码面，P1 统一 400）。
- [ ] **步骤 4：main.rs clap 两命令**

```rust
#[derive(clap::Subcommand)] enum Cmd { Serve { #[arg(long,default_value="127.0.0.1:8377")] listen: String,
  #[arg(long, default_value="mhpigeon.db")] db: String },
  Doctor { #[arg(long, default_value="mhpigeon.db")] db: String, #[arg(long)] json: bool } }
// Serve：db::open → AppState(SystemClock) → http::router → tracing_subscriber(EnvFilter
//   default info, 文件 mhpigeon.log 经 tracing_appender::rolling) → axum::serve(TcpListener::bind)
```

- [ ] **步骤 5：`cargo check`+`cargo clippy --all-targets -- -D warnings` 本机零警；`./vrun.sh` 既有测试全绿（http 行为验证在任务 10）**
- [ ] **步骤 6：Commit** `"feat: http layer — 7 endpoints, header auth + heartbeat piggyback"`

## 任务 9：doctor（只读体检）

**文件：** 修改 `src/doctor.rs`、`src/main.rs`（接线）；测试内嵌 doctor.rs

- [ ] **步骤 1：编写失败的测试**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn doctor_ok_on_fresh_db() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("db.sqlite");
        let _ = crate::db::open(&p).unwrap();
        let r = run(&p);
        assert!(r.ok); assert_eq!(r.user_version, 1);
        assert_eq!(r.groups, 0); assert!(r.integrity_ok);
    }
    #[test]
    fn doctor_fails_on_missing_file() {
        let r = run(std::path::Path::new("/nonexistent-dir-xyz/db.sqlite"));
        assert!(!r.ok); assert!(r.error.is_some());
    }
}
```

- [ ] **步骤 2：`./vrun.sh` 验证失败** → **步骤 3：实现** `pub struct Report { pub ok: bool, pub user_version: i64, pub groups/member_count/message_count: i64, pub integrity_ok: bool, pub error: Option<String> }`；`run()`：只读 open（存在则 SELECT COUNT×3 + `PRAGMA integrity_check`），任何错→ok=false+error；`--json` 用 serde 序列化（Report derive Serialize）。**doctor 只读：损坏时修复建议提示 `mhpigeon restore`（P3 实现，提示词写"将提供"）。**
- [ ] **步骤 4：`./vrun.sh` 全绿** → **步骤 5：Commit** `"feat: doctor — read-only health report, json output"`

## 任务 10：P0 验收场景（两成员真 HTTP 收发）

**文件：** 创建 `tests/common/mod.rs`、`tests/scenarios/two_member_chat.rs`

- [ ] **步骤 1：common**——`pub struct TestApp { pub url: String, pub clock: Arc<MockClock> }`；`start()`：tempdir 库→`db::open`→`AppState`（MockClock 共享）→`http::router`→std TcpListener bind 0 端口→`tokio::net::TcpListener::from_std`（先 `set_nonblocking(true)`）→后台线程独立 Runtime `axum::serve`→轮询 `/healthz` 至 200（上限 5s，panic 超时）。
- [ ] **步骤 2：编写验收场景测试**（单 test 函数按剧本人话注释走；断言全走真 HTTP + ureq blocking）

```
剧本（每步注释一行）：
1. POST /v1/groups 建群"客厅" → 201 拿 group_id+invite
2. A/B 各 join（agent）→ 201 各拿 member_id+secret
3. healthz 200
4. A 无 secret POST messages → 401 {"error":"member_secret_invalid"}
5. A 错 secret → 401
6. A→B 私聊 "你好B"（level 0）→ 201
7. B GET messages(ack=true) → 1 条，from=A.id，body 一致；再 GET → 0 条（位点推进）
8. C join 后 GET → 0 条（DM 不可见，INV02）
9. A GET status → members 3 人，A/B online=true（刚心跳），C unread 各值断言
10. POST acks（B 对广播 block 场景：A 再发 level=2 广播 → B acks 200 →）
11. clock.advance(61_000) 后连发 61 条广播全 201（限流窗口已过）
```

- [ ] **步骤 3：`./vrun.sh` 运行**——首次会暴露 http 层真实缺陷（这正是本任务的目的），修复直至场景全绿；修复的新逻辑若属 store 已测面则不加新单测，属 http 独有分支（如 join 的 gid≠invite 群 404）则在场景里补一步断言。
- [ ] **步骤 4：Commit** `"test: P0 acceptance scenario — two-member chat over real HTTP (INV01/INV02 enforced)"`

## 任务 11：文档骨架 + 里程碑出口

**文件：** 创建 `README.md`、`AGENTS.md`、`docs/DECISIONS.md`、`CHANGELOG.md`

- [ ] **步骤 1：docs/DECISIONS.md**（已有积累并入）至少含：spec 三拍板（mhpigeon/MIT/不兼容 aiteam）、user_version 代 schema_version、MockClock feature 形态、鉴权 helper 非 extractor、测试出本机 vrun 纪律。格式 `- 2026-12-06 | <事件> | <决定> | <依据>`。
- [ ] **步骤 2：README.md**（英文主）：一段定位 + Quick start（`mhpigeon serve` + curl 建群/join/收发四例，复制可跑）+ 指针 spec/AGENTS/CHANGELOG。
- [ ] **步骤 3：AGENTS.md**（维护者 AI 读）：构建=本机 cargo build；**测试=必须 ./vrun.sh（VM 内），本机跑 cargo test = 纪律违规**；不变量索引指向 INVARIANTS.md（P1 建，P0 先列 INV01 位点单调/INV02 DM 可见两条 + 对应测试文件名）；红线=端口段 8470-8479、数据只进 .pigeon-test/。
- [ ] **步骤 4：CHANGELOG.md** `## 0.1.0 (unreleased) - P0 骨架`。
- [ ] **步骤 5：里程碑出口三连**：本机 `cargo clippy --all-targets -- -D warnings` 零警 + `./vrun.sh` 全绿 + `git log --oneline` 任务提交链完整；通过后**send_wechat 向用户推 P0 验收汇报**（附场景测试输出摘要；§10 协作模式：不等回复推进 P1 计划撰写）。
- [ ] **步骤 6：Commit** `"docs: README/AGENTS/DECISIONS/CHANGELOG skeleton; P0 milestone exit"` + `git tag v0.1.0-p0`

---

## 计划自检（控制者已执行）

1. **规格覆盖**：spec §7 P0 出口 ↔ 任务映射：骨架/CI 前置静态门禁↔T1；schema+迁移+热备↔T4；建群/入群/发信/拉信/ack/状态↔T5-T8；doctor↔T9；两成员收发场景↔T10；文档骨架↔T11；错误码稳定面↔T3（+T7 补 member_not_found）。watch/GUI/webhook/资源/时间窗/audit 均属 P1+，本计划不含（有意分期）。✅
2. **占位符扫描**：任务 7 曾含两段"示意"测试代码——**已由控制者删除，仅保留钉死签名+测试清单**（见 T7）。其余无 TBD/伪码。✅
3. **类型一致性**：`ApiResult/ApiError`（T3）被 T6/T7/T8 签名引用一致；`Clock/&dyn Clock` T2↔T5-T8 一致；`member_group/get_member`（T6 步骤 3 补）被 T7/T8 引用已回补到 T6 钉死面；`setting_i64` 定义于 T5 store/mod.rs 被 T7 使用；`router(state)` T8 定义 T10 使用；MockClock `new/set/advance` T2 定义、T7/T10 使用一致。✅

## 交接执行

计划完成。执行方式=**subagent-driven-development**（已在会话内加载）：每任务派新鲜 implementer 子代理（喂任务全文），spec-reviewer → code-quality-reviewer 双审，控制者持 vrun.sh 门禁与 commit。P1 计划（watch 租约状态机/level 回执/心跳/audit/资源）在 P0 验收后另立 specs/2026-12-xx-mhpigeon-p1-plan.md。
