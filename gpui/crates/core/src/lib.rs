//! Engine connections and Docker Engine API calls for ContainerUI, with no UI.
//!
//! The engine API runs on a tokio runtime owned here. Callers on other executors
//! (the UI) spawn work with [`spawn`] and await the returned handle.

pub mod api;
pub mod engine;
pub mod hub;
pub mod model;
pub mod ports;
pub mod settings;
pub mod suggest;
pub mod update;
pub mod util;
#[cfg(windows)]
mod wsl;

use std::future::Future;
use std::sync::OnceLock;

pub use bollard::Docker;

fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .thread_name("containerui-io")
            .enable_all()
            .build()
            .expect("tokio runtime")
    })
}

/// Runs a future on the engine runtime. The handle can be awaited from any executor.
pub fn spawn<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    runtime().spawn(future)
}

/// Runs a future on the engine runtime and maps a join failure into an error.
pub async fn run<T, F>(future: F) -> anyhow::Result<T>
where
    F: Future<Output = anyhow::Result<T>> + Send + 'static,
    T: Send + 'static,
{
    spawn(future).await.map_err(|e| anyhow::anyhow!("The task stopped unexpectedly: {e}"))?
}
