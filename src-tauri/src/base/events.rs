//! 轻量 SSE 事件总线：后台（微信看门狗 / 关注检查）一有新动态就 emit，前端 EventSource 收到立刻刷新，
//! 把「DB → 前端界面」那步做成真推，不再等 3 秒轮询。没人连着时 emit 是 no-op；丢事件也不要紧（前端仍有轮询兜底）。
use std::sync::OnceLock;

use tokio::sync::broadcast;

static TX: OnceLock<broadcast::Sender<String>> = OnceLock::new();

fn tx() -> &'static broadcast::Sender<String> {
    TX.get_or_init(|| broadcast::channel(64).0)
}

/// 推一条事件（kind 作为 SSE event 名，前端按名分发，如 "wx"）。
pub fn emit(kind: &str) {
    let _ = tx().send(kind.to_string());
}

/// SSE 路由订阅一个接收端。
pub fn subscribe() -> broadcast::Receiver<String> {
    tx().subscribe()
}
