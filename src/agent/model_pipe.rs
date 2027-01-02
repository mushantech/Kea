//! An opt-in text pipe for user-written programs. No background daemon,
//! conversation sharing, provider credentials or embedded agent workflow.
use super::{context::HARD, provider::Turn};
use crate::error::{Result, STORAGE};
use axum::{Router, extract::DefaultBodyLimit, http::StatusCode, routing::post};
use std::{
    fs::{self, OpenOptions},
    future::{Future, IntoFuture},
    io::Write,
    path::Path,
};
use tokio::sync::{mpsc, oneshot};

#[cfg(unix)]
const HELPER: &str = r#"#!/bin/bash
exec /usr/bin/curl -q -fsS --noproxy '*' --unix-socket "${0%/*}/model.sock" --data-binary @- http://localhost/
"#;

struct Files<'a>(&'a Path);
impl Drop for Files<'_> {
    fn drop(&mut self) {
        #[cfg(unix)]
        let _ = fs::remove_file(self.0.join("model.sock"));
        #[cfg(windows)]
        let _ = fs::remove_file(self.0.join("model.curl"));
        let _ = fs::remove_file(self.0.join("kea-model"));
    }
}

type Request = (String, oneshot::Sender<Result<String>>);

/// The script owns scheduling and composition. Process its model calls in
/// order. Dropping the script also drops the active provider request.
pub(super) async fn serve<T, F: Future<Output = Result<Turn>>>(
    tools: &Path,
    run: impl Future<Output = Result<T>>,
    query: impl Fn(String) -> F,
    tokens: &mut Option<u64>,
) -> Result<T> {
    let _files = Files(tools);
    #[cfg(unix)]
    let (listener, route_path) = {
        use std::os::unix::fs::OpenOptionsExt;
        let mut helper = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .open(tools.join("kea-model"))?;
        helper.write_all(HELPER.as_bytes())?;
        (
            tokio::net::UnixListener::bind(tools.join("model.sock"))?,
            String::from("/"),
        )
    };
    #[cfg(windows)]
    let (listener, route_path) = {
        // The one-shot local capability lives in the invocation's private
        // tools directory. Neither it nor the prompt appears on a command line.
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let path = format!("/{}", crate::storage::new_id()?);
        let mut config = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(tools.join("model.curl"))?;
        writeln!(config, "url = \"http://{}{path}\"", listener.local_addr()?)?;
        let mut helper = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(tools.join("kea-model"))?;
        helper.write_all(
            br##"#!/bin/bash
exec curl.exe -q -fsS --noproxy '*' --config "$(dirname "$0")/model.curl" --data-binary @-
"##,
        )?;
        (listener, path)
    };
    let (tx, mut rx) = mpsc::channel::<Request>(1);
    let route = post(move |text: String| {
        let tx = tx.clone();
        async move {
            let (reply, answer) = oneshot::channel();
            tx.send((text, reply))
                .await
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            answer.await.unwrap_or(Err(STORAGE)).map_err(|e| e.0)
        }
    });
    let service = Router::new()
        .route(&route_path, route)
        .layer(DefaultBodyLimit::max(HARD));
    let respond = async {
        while let Some((text, mut reply)) = rx.recv().await {
            if reply.is_closed() {
                continue;
            }
            let response = tokio::select! {
                _=reply.closed()=>continue,
                value=query(text)=>value,
            };
            *tokens = tokens
                .zip(response.as_ref().ok().and_then(|t| t.tokens))
                .and_then(|(a, b)| a.checked_add(b));
            let _ = reply.send(response.map(|v| v.content));
        }
    };
    tokio::select! {
        biased;
        done=run=>done,
        _=axum::serve(listener,service).into_future()=>Err(STORAGE),
        _=respond=>Err(STORAGE),
    }
}
