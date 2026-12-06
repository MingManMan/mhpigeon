#[test]
fn doctor_cli_json_exit_codes() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("ok.sqlite");
    // 先建库（用库 API 初始化，等价 serve 首启）
    { let c = mhpigeon::db::open(&db).unwrap(); drop(c); }
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_mhpigeon"))
        .args(["doctor", "--db", db.to_str().unwrap(), "--json"])
        .output().unwrap();
    assert!(out.status.success(), "stdout={} stderr={}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["all_pass"], true);
    assert_eq!(v["checks"].as_array().unwrap().len(), 4);
    // 垃圾文件 → 非零退出
    let bad = d.path().join("bad.sqlite");
    std::fs::write(&bad, b"junk not sqlite").unwrap();
    let out2 = std::process::Command::new(env!("CARGO_BIN_EXE_mhpigeon"))
        .args(["doctor", "--db", bad.to_str().unwrap(), "--json"])
        .output().unwrap();
    assert!(!out2.status.success());
    let v2: serde_json::Value = serde_json::from_slice(&out2.stdout).unwrap();
    assert_eq!(v2["all_pass"], false);
}
