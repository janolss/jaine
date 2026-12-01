# Synthetic host-controlled text-plan probe

This page describes **only the test fixture**. It is not in itself evidence of a
working provider or an implementation of ADR-012.
`copilot::tests::host_loop_probe::synthetic_sdk_text_plan_uses_existing_host_tool_gate`
runs in the regular Rust CI on Unix. It uses SDK 2.0.4 with a simulated CLI
process and a synthetic local MCP server; no real model, Copilot, modelM8 or 2c8
is called.

The fixture explores a possible alternative path after issues #75 and #77: a
tool-free SDK text turn could return a JSON-encoded tool proposal. The test's
adapter parses the proposal as a JAIne message, after which the existing JAIne
loop and `run_tool` perform the allowed MCP calls and send the result to the next
simulated model turn. In the probe, JAIne owns the loop, not the SDK. The
simulated CLI replays predetermined answers and does not show that a real model
follows this contract.

The probe checks a synthetic read call and follow-up, that `delete_model` never
reaches MCP, that another repository is rejected, that invalid JSON aborts, and
that the SDK session's tool list is empty. It does not verify real CLI behaviour
or that tools are blocked by a real CLI; it only sees the setting in the mock's
wire request. An unknown tool request is reported as used by the existing
`tools_used`, even though it was not executed.

A separate experimental source-grounded web flow was added later (see
[chat behaviour](../docs/chat.md#how-copilot-is-used)). It uses a text plan for
JAIne's existing source-grounded flow, not this probe's generic multi-turn
adapter. The second synthetic fixture,
`experimental_grounded_web_flow_uses_modelm8_and_fails_closed`, uses the web API
and mocks both the CLI and the MCP server. Authentication, model access and real
credentials are not verified. Text-based instructions do not replace security
checks.

Run it only in regular CI or, in an isolated test environment with the
dependencies installed, with
`cargo test --locked synthetic_sdk_text_plan_uses_existing_host_tool_gate`.
The test starts the local Python mock, not the Copilot CLI.
