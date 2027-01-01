//! An opt-in text pipe for user-written programs. No background daemon,
//! conversation sharing, provider credentials or embedded agent workflow.
use super::{context::HARD, provider::Turn};
use crate::error::{Result, STORAGE};
use axum::{Router, extract::DefaultBodyLimit, http::StatusCode, routing::post};
use std::{
    fs::{self, OpenOptions},
    future::{Future, IntoFuture},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
use tokio::{
    net::UnixListener,
    sync::{mpsc, oneshot},
};

const HELPER: &str = r#"#!/bin/bash
exec /usr/bin/curl -q -fsS --noproxy '*' --unix-socket "${0%/*}/model.sock" --data-binary @- http://localhost/
"#;

struct Files<'a>(&'a Path);
impl Drop for Files<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join("model.sock"));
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
    let mut helper = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o700)
        .open(tools.join("kea-model"))?;
    let _files = Files(tools);
    helper.write_all(HELPER.as_bytes())?;
    drop(helper);
    let listener = UnixListener::bind(tools.join("model.sock"))?;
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
        .route("/", route)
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
