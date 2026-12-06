//! cleanup 子命令：retention 物理删除过期消息行（INV14：未回执 block 永不删、
//! cursors 绝不触碰——位点单调不依赖行存在）。默认 dry-run；单实例纪律=活库先停
//! serve（help 注明）。审计埋点随 store::cleanup::purge 自埋，CLI 不重复记。

use std::path::Path;

use crate::clock::{Clock, SystemClock};

/// `cleanup --db X [--days N] [--yes]`。days 缺省=读 settings.retention_days
/// （0/缺键=永久 no-op exit 0）；显式 --days 覆盖（0 同永久）；负数/>36500（溢出防护）
/// →exit 1。返回进程 exit code。
pub fn cmd_cleanup(db_path: &Path, days: Option<i64>, yes: bool) -> i32 {
    if !db_path.exists() {
        eprintln!("error: no database at {}", db_path.display());
        return 1;
    }
    let conn = match crate::db::open(db_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: cannot open database at {}: {e}", db_path.display());
            return 1;
        }
    };
    let days = days.unwrap_or_else(|| crate::store::setting_i64(&conn, "retention_days", 0));
    if days == 0 {
        println!("retention=0（永久保留策略），无事可做");
        return 0;
    }
    if days < 0 {
        eprintln!("error: --days 不能为负（0=永久保留），got {days}");
        return 1;
    }
    if days > 36_500 {
        eprintln!("error: --days 过大（上限 36500≈100 年，溢出防护），got {days}");
        return 1;
    }
    let Some(window_ms) = days.checked_mul(86_400_000) else {
        eprintln!("error: --days {days} 换算溢出");
        return 1;
    };
    let cutoff = SystemClock.now_ms() as i64 - window_ms;
    let plan = match crate::store::cleanup::plan(&conn, cutoff) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: 清理计划失败: {}", e.code());
            return 1;
        }
    };
    for (gid, gname, n, oldest) in &plan.per_group {
        let oldest = oldest.map(|t| t.to_string()).unwrap_or_else(|| "-".into());
        println!("{gid}  {gname}  候选 {n}（最老 {oldest}）");
    }
    println!("合计 候选 {}", plan.total);
    if !yes {
        if plan.total > 0 {
            println!("加 --yes 执行");
        }
        return 0;
    }
    let deleted = match crate::store::cleanup::purge(&conn, cutoff, &SystemClock) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("error: 清理执行失败: {}", e.code());
            return 1;
        }
    };
    let mut total = 0u64;
    for (gid, n) in &deleted {
        println!("已删 {n} 行 <{gid}>");
        total += n;
    }
    println!("合计 已删 {total}（各删量>0 群已记 audit cleanup；0 删群不留痕）");
    0
}
