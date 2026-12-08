//! A tokio runtime beside GPUI's own executor, as Zed's `gpui_tokio` does it, for gpui-fast.
//!
//! GPUI runs futures on its own executor (the main thread and a pool of background threads),
//! which is not tokio. Futures of tokio's world (reqwest, hyper, `tokio::process`, tokio's timers)
//! need tokio's reactor and panic without it. So the app keeps one tokio runtime as a GPUI
//! global, [`Tokio::spawn`] runs a future there, and the GPUI [`Task`] it returns is awaited from
//! GPUI code as any other:
//!
//! ```ignore
//! gpui_tokio::init(cx);
//! // ...
//! let task = Tokio::spawn(cx, async move { client.get(url).send().await });
//! cx.spawn(async move |this, cx| {
//!     let answer = task.await; // Result<_, JoinError>
//!     this.update(cx, |this, cx| { /* ... */ })
//! })
//! .detach();
//! ```
//!
//! Dropping the returned task aborts the tokio task, as dropping a GPUI task cancels it;
//! `detach()` lets it run to its end.

use gpui::{App, AppContext, Global, Task};
use std::future::Future;
use tokio::runtime::{Handle, Runtime};
use tokio::task::AbortHandle;

pub use tokio::task::JoinError;

/// Threads of the default runtime. Its work is network I/O and waiting on child processes: two
/// threads keep a few hundred requests moving.
const WORKER_THREADS: usize = 2;

/// Starts the default runtime and makes it the app's. Call once, before the first spawn.
pub fn init(cx: &mut App) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(WORKER_THREADS)
        .thread_name("tokio-worker")
        .enable_all()
        .build()
        .expect("the tokio runtime could not start");
    init_with_runtime(cx, runtime);
}

/// Makes `runtime` the app's. It is shut down, without waiting for its tasks, when the app quits.
pub fn init_with_runtime(cx: &mut App, runtime: Runtime) {
    cx.set_global(GlobalTokio {
        runtime: Some(runtime),
        handle: None,
    });
    // Removing the global drops it, and its `Drop` shuts the runtime down: its threads do not
    // outlive the app's last frame.
    cx.on_app_quit(|cx| {
        if cx.has_global::<GlobalTokio>() {
            drop(cx.remove_global::<GlobalTokio>());
        }
        async {}
    })
    .detach();
}

/// Uses a runtime someone else owns (a test, a host that already runs tokio).
pub fn init_with_handle(cx: &mut App, handle: Handle) {
    cx.set_global(GlobalTokio {
        runtime: None,
        handle: Some(handle),
    });
}

struct GlobalTokio {
    runtime: Option<Runtime>,
    handle: Option<Handle>,
}

impl GlobalTokio {
    fn handle(&self) -> Handle {
        match (&self.runtime, &self.handle) {
            (Some(runtime), _) => runtime.handle().clone(),
            (None, Some(handle)) => handle.clone(),
            (None, None) => unreachable!("GlobalTokio holds a runtime or a handle"),
        }
    }
}

impl Global for GlobalTokio {}

impl Drop for GlobalTokio {
    fn drop(&mut self) {
        // Dropping a runtime blocks until its tasks end, and panics on a thread that is already
        // inside an async context. Neither is wanted when the app goes away.
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

/// Aborts the tokio task when the GPUI task that waits on it is dropped.
struct AbortOnDrop(AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        // A no-op for a task that has ended.
        self.0.abort();
    }
}

/// Access to the app's tokio runtime.
pub struct Tokio;

impl Tokio {
    /// Runs `future` on the tokio runtime. The returned task resolves to its output, or to a
    /// [`JoinError`] if it panicked or was aborted.
    pub fn spawn<C, F, R>(cx: &C, future: F) -> Task<Result<R, JoinError>>
    where
        C: AppContext,
        F: Future<Output = R> + Send + 'static,
        R: Send + 'static,
    {
        cx.read_global(|tokio: &GlobalTokio, cx| {
            let join = tokio.handle().spawn(future);
            let abort = AbortOnDrop(join.abort_handle());
            cx.background_spawn(async move {
                let _abort = abort;
                join.await
            })
        })
    }

    /// [`Tokio::spawn`] for a fallible future, its [`JoinError`] turned into the future's own error.
    pub fn spawn_result<C, F, T, E>(
        cx: &C,
        future: F,
        on_join_error: impl FnOnce(JoinError) -> E + Send + 'static,
    ) -> Task<Result<T, E>>
    where
        C: AppContext,
        F: Future<Output = Result<T, E>> + Send + 'static,
        T: Send + 'static,
        E: Send + 'static,
    {
        cx.read_global(|tokio: &GlobalTokio, cx| {
            let join = tokio.handle().spawn(future);
            let abort = AbortOnDrop(join.abort_handle());
            cx.background_spawn(async move {
                let _abort = abort;
                join.await.unwrap_or_else(|e| Err(on_join_error(e)))
            })
        })
    }

    /// The runtime's handle, for code that spawns on it directly or enters it.
    pub fn handle(cx: &App) -> Handle {
        cx.global::<GlobalTokio>().handle()
    }
}
