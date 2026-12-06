//! mhpigeon — 多 agent 会话通讯服务器（库入口）。
//! 模块骨架：各模块为后续任务占位，当前为空实现。

pub mod cli;
pub mod clock;
pub mod db;
pub mod doctor;
pub mod error;
pub mod http;
pub mod state;
pub mod store;
pub mod webhook;

#[cfg(test)]
mod smoke {
    #[test]
    fn pipeline_smoke() {
        assert_eq!(1 + 1, 2);
    }
}
