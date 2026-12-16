// Exercise the App Server test binary with a real Agent, an isolated home and a
// loopback model provider. The in-process client declines the permission request.
import { spawn } from "node:child_process";
import { once } from "node:events";
import { createServer } from "node:http";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";

const [directory, binary] = process.argv.slice(2);
const candidate = path.resolve(directory);
const { agent, runtimeVersion } = JSON.parse(readFileSync(path.join(candidate, "manifest.json")));
const home = mkdtempSync(path.join(tmpdir(), "openaide-qualify-"));
const codex = path.join(home, "codex");
mkdirSync(codex);
mkdirSync(path.join(home, ".claude"));
writeFileSync(path.join(home, ".claude/settings.json"), JSON.stringify({permissions: {defaultMode: "default", ask: ["Bash"]}}));
const server = createServer();
let toolRequests = 0;

function responses(useTool) {
  const item = useTool
    ? { type: "function_call", id: "fc_fixture", call_id: "call_fixture", name: "exec_command",
      arguments: JSON.stringify({ cmd: "echo fixture", sandbox_permissions: "require_escalated", justification: "Test permission" }) }
    : { type: "message", id: "msg_fixture", role: "assistant", content: [{ type: "output_text", text: "done" }] };
  const id = useTool ? "resp_tool" : "resp_end";
  return [
    { type: "response.created", response: { id } },
    { type: "response.output_item.done", output_index: 0, item },
    { type: "response.completed", response: { id, usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 } } },
  ];
}

function messages(model, tool) {
  const block = tool ? { type: "tool_use", id: "toolu_fixture", name: tool, input: {} } : { type: "text", text: "" };
  const delta = tool ? { type: "input_json_delta", partial_json: JSON.stringify({ command: "touch permission-fixture", description: "Test permission" }) }
    : { type: "text_delta", text: "done" };
  return [
    { type: "message_start", message: { id: "msg_fixture", model, type: "message", role: "assistant",
      content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: 1, output_tokens: 0 } } },
    { type: "content_block_start", index: 0, content_block: block },
    { type: "content_block_delta", index: 0, delta },
    { type: "content_block_stop", index: 0 },
    { type: "message_delta", delta: { stop_reason: tool ? "tool_use" : "end_turn", stop_sequence: null }, usage: { output_tokens: 2 } },
    { type: "message_stop" },
  ];
}

server.on("request", async (req, res) => {
  let data = "";
  for await (const chunk of req) data += chunk;
  const endpoint = req.url.split("?")[0];
  if (!endpoint.endsWith("/messages") && !endpoint.endsWith("/responses")) {
    res.writeHead(404); res.end(); return;
  }
  let body;
  try { body = JSON.parse(data); } catch { res.writeHead(400); res.end(); return; }
  const tool = body.tools?.find((item) => /^(bash|exec_command)$/i.test(item.name))?.name;
  const useTool = tool && toolRequests++ === 0;
  console.log("provider response", { toolAvailable: Boolean(tool), requestedPermission: Boolean(useTool) });
  const events = endpoint.endsWith("/responses") ? responses(useTool) : messages(body.model, useTool ? tool : undefined);
  res.writeHead(200, { "content-type": "text/event-stream" });
  res.end(events.map((event) => `event: ${event.type}\ndata: ${JSON.stringify(event)}\n\n`).join(""));
});

server.listen(0, "127.0.0.1");
await once(server, "listening");
const url = "http://127.0.0.1:" + server.address().port;
const claude = "claude-sonnet-4-6";
const model = agent === "codex" ? "gpt-5.5" : agent === "claude-code" ? "sonnet" : claude;
const config = {
  model: "gpt-5.5", model_provider: "fixture", cli_auth_credentials_store: "file",
  model_providers: { fixture: { name: "fixture", base_url: url + "/v1", wire_api: "responses", env_key: "FIXTURE_KEY" } },
};
writeFileSync(path.join(codex, "config.toml"), `model = "gpt-5.5"
model_provider = "fixture"
[model_providers.fixture]
name = "fixture"
base_url = "${url}/v1"
wire_api = "responses"
env_key = "FIXTURE_KEY"
`);
const env = {
  HOME: home, PATH: process.env.PATH, TMPDIR: home, LANG: "C.UTF-8", CI: "true",
  OPENAIDE_TEST_AGENT: agent, OPENAIDE_TEST_MODEL: model, OPENAIDE_TEST_AGENT_DIR: candidate,
  OPENAIDE_TEST_VERSION: runtimeVersion, OPENAIDE_STORAGE_ROOT: path.join(home, "state"),
  CODEX_HOME: codex, CODEX_CONFIG: JSON.stringify(config), INITIAL_AGENT_MODE: "read-only",
  FIXTURE_KEY: "fixture", CODEX_API_KEY: "fixture", OPENAI_BASE_URL: url + "/v1",
  ANTHROPIC_API_KEY: "fixture", ANTHROPIC_BASE_URL: url,
  CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1",
  OPENCODE_DISABLE_MODELS_FETCH: "true", OPENCODE_CONFIG_CONTENT: JSON.stringify({
    model: "anthropic/" + claude, enabled_providers: ["anthropic"], permission: { bash: "ask" },
    provider: { anthropic: { options: { baseURL: url + "/v1" }, models: { [claude]: { name: "Fixture" } } } },
  }),
};
try {
  const child = spawn(path.resolve(binary), ["--ignored", "--exact", "agent::acp::tests::integration_release::qualify_agent_release"],
    { env, cwd: home, stdio: ["ignore", "pipe", "inherit"], timeout: 600_000 });
  let passed = false;
  const lines = createInterface({ input: child.stdout });
  lines.on("line", (line) => {
    if (line.startsWith("test result: ok. 1 passed")) passed = true;
    console.log(line);
  });
  const [code] = await once(child, "close");
  if (code || !passed || !toolRequests) throw new Error("Managed integration qualification failed");
} finally {
  server.closeAllConnections();
  server.close();
  rmSync(home, { recursive: true, force: true });
}
