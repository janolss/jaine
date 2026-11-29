use std::{sync::Arc, time::Duration};

use copilot_sdk::{Client, ClientMode, CreateSessionOptions, Tool};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};
use tokio::time::timeout;

async fn read_frame(stream: &mut DuplexStream) -> Value {
    let mut header = Vec::new();
    loop {
        header.push(stream.read_u8().await.unwrap());
        if header.ends_with(b"\r\n\r\n") {
            break;
        }
        assert!(header.len() < 128);
    }
    let header = std::str::from_utf8(&header).unwrap();
    let size: usize = header
        .trim()
        .strip_prefix("Content-Length: ")
        .unwrap()
        .parse()
        .unwrap();
    assert!(size < 100_000);
    let mut body = vec![0; size];
    stream.read_exact(&mut body).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}

async fn write_frame(stream: &mut DuplexStream, value: Value) {
    let body = serde_json::to_vec(&value).unwrap();
    stream
        .write_all(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes())
        .await
        .unwrap();
    stream.write_all(&body).await.unwrap();
    stream.flush().await.unwrap();
}

async fn reply(stream: &mut DuplexStream, request: &Value, result: Value) {
    write_frame(
        stream,
        json!({"jsonrpc":"2.0", "id":request["id"], "result":result}),
    )
    .await;
}

async fn event(stream: &mut DuplexStream, session_id: &str, kind: &str, data: Value) {
    write_frame(
        stream,
        json!({
            "jsonrpc":"2.0", "method":"session.event", "params":{
                "sessionId":session_id,
                "event":{"id":kind,"timestamp":"2026-01-01T00:00:00Z","type":kind,"data":data}
            }
        }),
    )
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn declaration_only_transport_does_not_establish_loop_ownership() {
    timeout(Duration::from_secs(10), probe())
        .await
        .expect("probe timed out");
}

#[tokio::test(flavor = "current_thread")]
async fn empty_chat_configuration_and_synthetic_reply() {
    timeout(Duration::from_secs(10), async {
        let (client_write, mut server_read) = duplex(65536);
        let (mut server_write, client_read) = duplex(65536);
        let cwd = std::env::current_dir().unwrap();
        let client =
            Client::from_streams(ClientMode::Empty, client_read, client_write, cwd.clone())
                .unwrap();

        let create = tokio::spawn({
            let client = client.clone();
            async move {
                client
                    .create_session(
                        CreateSessionOptions::default()
                            .with_tools(|tools| tools.with_available_tools(Vec::<String>::new())),
                    )
                    .await
                    .unwrap()
            }
        });
        let req = read_frame(&mut server_read).await;
        assert_eq!(req["method"], "session.create");
        assert_eq!(req["params"]["tools"]["availableTools"], json!([]));
        assert!(req["params"]["tools"]["definitions"].is_null());
        let id = req["params"]["sessionId"].as_str().unwrap().to_string();
        reply(
            &mut server_write,
            &req,
            json!({"sessionId":id,"workspacePath":cwd}),
        )
        .await;
        let req = read_frame(&mut server_read).await;
        assert_eq!(req["method"], "session.options.update");
        assert_eq!(req["params"]["tools"]["manageScheduleEnabled"], false);
        assert_eq!(req["params"]["plugins"]["installed"], json!([]));
        reply(&mut server_write, &req, json!({"success":true})).await;
        let session = Arc::new(create.await.unwrap());
        let mut events = session.subscribe();
        let send = tokio::spawn({
            let session = session.clone();
            async move { session.send("synthetic-local-only").await.unwrap() }
        });
        let req = read_frame(&mut server_read).await;
        assert_eq!(req["method"], "session.send");
        assert_eq!(req["params"]["prompt"], "synthetic-local-only");
        reply(&mut server_write, &req, json!({"messageId":"u1"})).await;
        assert_eq!(send.await.unwrap(), "u1");
        event(
            &mut server_write,
            &id,
            "assistant.message",
            json!({"messageId":"a1","originatingMessageId":"u1","content":"synthetic answer"}),
        )
        .await;
        let reply = events.recv().await.unwrap();
        assert_eq!(reply.event_type, "assistant.message");
        assert_eq!(reply.data["content"], "synthetic answer");
        assert!(reply.data["toolRequests"].is_null());
        assert!(
            timeout(Duration::from_millis(250), read_frame(&mut server_read))
                .await
                .is_err()
        );
    })
    .await
    .expect("probe timed out");
}

async fn probe() {
    let (client_write, mut server_read) = duplex(65536);
    let (mut server_write, client_read) = duplex(65536);
    let cwd = std::env::current_dir().unwrap();
    let client =
        Client::from_streams(ClientMode::Empty, client_read, client_write, cwd.clone()).unwrap();

    let check = tokio::spawn({
        let client = client.clone();
        async move { client.verify_protocol_version().await.unwrap() }
    });
    let req = read_frame(&mut server_read).await;
    assert_eq!(req["method"], "connect");
    reply(
        &mut server_write,
        &req,
        json!({"ok":true,"protocolVersion":4,"version":"fake"}),
    )
    .await;
    check.await.unwrap();

    let missing = client.create_session(CreateSessionOptions::default()).await;
    assert!(
        missing.is_err(),
        "Empty must require explicit tool allowlist"
    );

    let create = tokio::spawn({
        let client = client.clone();
        async move {
            client
                .create_session(CreateSessionOptions::default().with_tools(|tools| {
                    tools
                        .with_available_tools(["custom:synthetic_read"])
                        .with_definitions([Tool::new("synthetic_read")
                            .with_description("Synthetic fixture only")
                            .with_parameters(json!({"type":"object"}))
                            .with_is_terminal(true)])
                }))
                .await
                .unwrap()
        }
    });
    let req = read_frame(&mut server_read).await;
    assert_eq!(req["method"], "session.create");
    assert_eq!(
        req["params"]["tools"]["availableTools"],
        json!(["custom:synthetic_read"])
    );
    assert_eq!(
        req["params"]["tools"]["definitions"][0]["name"],
        "synthetic_read"
    );
    assert_eq!(req["params"]["tools"]["definitions"][0]["isTerminal"], true);
    assert_eq!(
        req["params"]["tools"]["definitions"][0]["hasHandler"],
        false
    );
    let id = req["params"]["sessionId"].as_str().unwrap().to_string();
    reply(
        &mut server_write,
        &req,
        json!({"sessionId":id,"workspacePath":cwd}),
    )
    .await;
    let req = read_frame(&mut server_read).await;
    assert_eq!(req["method"], "session.options.update");
    reply(&mut server_write, &req, json!({"success":true})).await;
    let session = Arc::new(create.await.unwrap());
    let mut sub = session.subscribe();

    let send = tokio::spawn({
        let session = session.clone();
        async move { session.send("synthetic-local-only").await.unwrap() }
    });
    let req = read_frame(&mut server_read).await;
    assert_eq!(req["method"], "session.send");
    assert_eq!(req["params"]["prompt"], "synthetic-local-only");
    reply(&mut server_write, &req, json!({"messageId":"u1"})).await;
    assert_eq!(send.await.unwrap(), "u1");

    event(
        &mut server_write,
        &id,
        "assistant.message",
        json!({
            "messageId":"a1","originatingMessageId":"u1","content":"",
            "toolRequests":[{"toolCallId":"c1","name":"synthetic_read","arguments":{"q":"fixture"}}]
        }),
    )
    .await;
    event(&mut server_write, &id, "external_tool.requested", json!({
        "requestId":"r1","sessionId":id,"toolCallId":"c1","toolName":"synthetic_read","arguments":{"q":"fixture"}
    })).await;
    // Deliberately adversarial fake runtime advances without waiting for the host.
    event(
        &mut server_write,
        &id,
        "assistant.message",
        json!({
            "messageId":"a2","originatingMessageId":"u1","content":"synthetic continuation"
        }),
    )
    .await;

    let mut seen = Vec::new();
    while seen.len() < 3 {
        let e = sub.recv().await.unwrap();
        seen.push((e.event_type, e.data));
    }
    assert_eq!(seen[0].0, "assistant.message");
    assert_eq!(seen[0].1["toolRequests"][0]["name"], "synthetic_read");
    assert_eq!(seen[0].1["toolRequests"][0]["arguments"]["q"], "fixture");
    assert_eq!(seen[1].0, "external_tool.requested");
    assert_eq!(seen[2].1["content"], "synthetic continuation");
    assert!(
        timeout(Duration::from_millis(250), read_frame(&mut server_read))
            .await
            .is_err(),
        "SDK unexpectedly dispatched an external tool result"
    );
    let delivery = tokio::spawn({
        let session = session.clone();
        async move {
            session
                .rpc()
                .tools()
                .handle_pending_tool_call(copilot_sdk::rpc::HandlePendingToolCallRequest {
                    request_id: "r1".into(),
                    result: Some(json!("synthetic result")),
                    ..Default::default()
                })
                .await
                .unwrap()
        }
    });
    let req = read_frame(&mut server_read).await;
    assert_eq!(req["method"], "session.tools.handlePendingToolCall");
    assert_eq!(req["params"]["requestId"], "r1");
    assert_eq!(req["params"]["result"], "synthetic result");
    reply(&mut server_write, &req, json!({"success":true})).await;
    assert!(delivery.await.unwrap().success);
    println!("PASS: SDK forwards proposals; no registered external tool handler ran.");
    println!("PASS: the host can send a synthetic pending-call result over RPC.");
    println!("PASS: the adversarial fake runtime continued without waiting for the observer.");
    println!("LIMIT: a fake runtime cannot establish real runtime tool-loop behavior.");
}
