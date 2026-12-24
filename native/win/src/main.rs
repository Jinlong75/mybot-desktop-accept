//! MyBot 助手（Windows）：替 MyBot 看控件、点按、截图，并盯着用户有没有动鼠标键盘。
//! 和 MyBot 之间每行一条 JSON，约定见 docs/plan/V2-contract.md 第 17 节，和 native/mac 是同一套。不联网，不写文件。
#![windows_subsystem = "windows"]

mod apps;
mod desk;
mod front;
mod input;
mod overlay;
mod shot;
mod support;
mod tree;
mod watch;

use std::io::BufRead;
use std::sync::mpsc::{Sender, channel};

use serde_json::Value;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};

use crate::support::*;

type Job = (i64, String, Request);

fn main() {
    // 各显示器缩放不同（125%、150%）时，位置一律按真实像素算。
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if std::env::args().any(|arg| arg == "--check") {
        emit(&permissions());
        return;
    }
    tree::join_com();
    let work = worker(|| {
        let mut desk = None;
        move |op, request| {
            // 没准备成就下一次请求时再试，不能一次失败就一直用不了。
            if desk.is_none() {
                desk = tree::Automation::start().map(desk::Desk::new);
            }
            match &mut desk {
                Some(desk) => desk.run(op, request),
                None => no("helper_failed"),
            }
        }
    });
    // 看用户在用哪个应用，和正在做的事互不等。
    let side = worker(|| {
        let mut auto = None;
        move |_, request| {
            if auto.is_none() {
                auto = tree::Automation::start();
            }
            match &auto {
                Some(auto) => front::run(auto, request),
                None => no("helper_failed"),
            }
        }
    });
    std::thread::spawn(move || {
        tree::join_com();
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let Ok(Value::Object(request)) = serde_json::from_str(&line) else { continue };
            let (Some(id), Some(op)) =
                (request.get("id").and_then(Value::as_i64), request.get("op").and_then(Value::as_str))
            else {
                continue;
            };
            let (op, request) = (op.to_string(), Request(request.clone()));
            if desk::URGENT.contains(&op.as_str()) {
                answer(id, desk::urgent(&op, &request));
            } else {
                let _ = if op == "front" { &side } else { &work }.send((id, op, request));
            }
        }
        // MyBot 退出了，助手也退出。正在打字的先停下；最多等 2 秒。
        front::unhold();
        watch::quit();
        watch::end();
        drop(work);
        wait(300);
        std::process::exit(0);
    });
    let mut ready = permissions();
    ready["event"] = "ready".into();
    emit(&ready);
    overlay::run();
}

/// 一个线程，一件一件地做。
fn worker<F>(make: fn() -> F) -> Sender<Job>
where
    F: FnMut(&str, &Request) -> Outcome<Value> + 'static,
{
    let (send, receive) = channel::<Job>();
    std::thread::spawn(move || {
        tree::join_com();
        let mut run = make();
        for (id, op, request) in receive {
            answer(id, run(&op, &request));
        }
    });
    send
}
