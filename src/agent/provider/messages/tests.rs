use super::*;
fn start() -> Value {
    json!({"type":"message_start","message":{"model":"fixture","role":"assistant","usage":{"input_tokens":24,"cache_read_input_tokens":50}}})
}
fn block(index: u64, content: Value) -> Value {
    json!({"type":"content_block_start","index":index,"content_block":content})
}
fn delta(index: u64, content: Value) -> Value {
    json!({"type":"content_block_delta","index":index,"delta":content})
}
fn stop(index: u64) -> Value {
    json!({"type":"content_block_stop","index":index})
}
fn decode(frames: Vec<Value>, end: &str, feed: &Feed, split: bool) -> Result<Turn> {
    let mut decoder = Decoder::default();
    let t = Target {
        model: "fixture",
        key: "test-gateway-value",
        step: 1,
        feed: Some(feed),
    };
    for frame in frames.into_iter().chain([
        json!({"type":"message_delta","delta":{"stop_reason":end},"usage":{"output_tokens":12}}),
        json!({"type":"message_stop"}),
    ]) {
        let raw = format!("event: {}\r\ndata: {frame}\r\n\r\n", frame["type"]);
        for bytes in raw.as_bytes().chunks(if split { 1 } else { 16384 }) {
            decoder.feed(bytes, &t)?;
        }
    }
    decoder.finish(&t)
}
#[test]
fn stream_public_summary_without_redacted_or_signed_data_and_merge_unicode() {
    let feed = Feed::new();
    let turn = decode(
        vec![
            start(),
            block(0, json!({"type":"thinking","thinking":""})),
            delta(0, json!({"type":"thinking_delta","thinking":"检查"})),
            delta(0, json!({"type":"thinking_delta","thinking":"总额"})),
            delta(
                0,
                json!({"type":"signature_delta","signature":"omit-signature"}),
            ),
            stop(0),
            block(1, json!({"type":"redacted_thinking","data":"omit-hidden"})),
            stop(1),
            block(2, json!({"type":"text","text":""})),
            delta(
                2,
                json!({"type":"text_delta","text":"好","reasoning_content":"omit-trace"}),
            ),
            stop(2),
        ],
        "end_turn",
        &feed,
        true,
    )
    .unwrap();
    let history = feed.history();
    assert_eq!(
        history[0],
        json!({"kind":"summary","turn":1,"text":"检查总额"})
    );
    assert_eq!(history[1], json!({"kind":"text","turn":1,"text":"好"}));
    assert!(!json!(history).to_string().contains("omit-"));
    assert_eq!(turn.usage.map(|u| u.input + u.output), Some(86));
    assert_eq!(turn.content, "好");
}
fn tool(part: &str) -> Vec<Value> {
    vec![
        start(),
        block(
            0,
            json!({"type":"tool_use","name":"bash","id":"call15","input":{}}),
        ),
        delta(0, json!({"type":"input_json_delta","partial_json":part})),
        stop(0),
    ]
}
#[test]
fn incomplete_tools_remain_data_even_when_the_fragment_would_parse() {
    for fragment in [r#"{"script":"rm"#, r#"{"script":"false"}"#] {
        let t = decode(tool(fragment), "max_tokens", &Feed::new(), true).unwrap();
        assert!(t.truncated);
        assert_eq!(t.drafts()["calls"][0]["arguments"], fragment);
    }
    let t = decode(tool(r#"{"script":"echo"#), "tool_use", &Feed::new(), true).unwrap();
    assert!(
        t.validate(&mut Default::default(), Default::default())
            .is_err()
    );
    let large = "x".repeat(120_000);
    let t = decode(
        tool(&json!({"script":large}).to_string()),
        "tool_use",
        &Feed::new(),
        false,
    )
    .unwrap();
    t.validate(&mut Default::default(), Default::default())
        .unwrap();
    let t = decode(
        vec![
            start(),
            block(0, json!({"type":"text","text":large})),
            stop(0),
        ],
        "end_turn",
        &Feed::new(),
        false,
    )
    .unwrap();
    assert_eq!(t.content.len(), 120_000);
}
#[test]
fn premature_end_wrong_model_and_split_credentials_fail_before_execution() {
    let feed = Feed::new();
    let mut altered = start();
    altered["message"]["model"] = json!("wrong");
    assert!(decode(vec![altered], "end_turn", &feed, true).is_err());
    assert!(
        decode(
            vec![
                start(),
                block(0, json!({"type":"text","text":"test-gate"})),
                delta(0, json!({"type":"text_delta","text":"way-value"})),
                stop(0)
            ],
            "end_turn",
            &feed,
            true
        )
        .is_err()
    );
    assert!(feed.history().is_empty());
    let t = Target {
        model: "fixture",
        key: "test-gateway-value",
        step: 1,
        feed: None,
    };
    let mut decoder = Decoder::default();
    for frame in tool(r#"{"script":"echo ok"}"#) {
        decoder.frame(frame, &t).unwrap();
    }
    assert!(decoder.finish(&t).is_err());
}

#[test]
fn split_credentials_in_adjacent_blocks_are_never_streamed() {
    let feed = Feed::new();
    let frames = vec![
        start(),
        block(0, json!({"type":"text","text":"test-gate"})),
        stop(0),
        block(1, json!({"type":"text","text":"way-value"})),
        stop(1),
    ];
    assert!(decode(frames, "end_turn", &feed, true).is_err());
    assert!(feed.history().is_empty());
}
