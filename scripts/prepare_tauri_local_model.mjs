#!/usr/bin/env node
// 跨平台调用 prepare_tauri_local_model.py：Windows 通常只有 python/py，macOS/Linux 通常只有 python3。
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import path from "node:path";

const here = path.dirname(fileURLToPath(import.meta.url));
const script = path.join(here, "prepare_tauri_local_model.py");
const candidates =
  process.platform === "win32"
    ? [[process.env.PYTHON, []], ["python", []], ["py", ["-3"]], ["python3", []]]
    : [[process.env.PYTHON, []], ["python3", []], ["python", []]];

let lastErr = "";
for (const [cmd, prefix] of candidates) {
  if (!cmd) continue;
  const probe = spawnSync(cmd, [...prefix, "--version"], { stdio: "ignore" });
  if (probe.error || probe.status !== 0) {
    lastErr = probe.error ? String(probe.error) : `exit ${probe.status}`;
    continue;
  }
  const r = spawnSync(cmd, [...prefix, script, ...process.argv.slice(2)], { stdio: "inherit", env: { ...process.env, PYTHONUTF8: "1", PYTHONIOENCODING: "utf-8" } });
  process.exit(r.status ?? 1);
}
console.error(`PREPARE_LOCAL_MODEL 失败：找不到可用的 Python 3（${lastErr || "未安装"}）`);
process.exit(1);