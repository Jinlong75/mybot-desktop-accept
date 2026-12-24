// 和“MyBot 助手”直接说话，验收脚本共用。
import { spawn } from "node:child_process";
import { join } from "node:path";
import { createInterface } from "node:readline";

export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

export const words = {
  working: "MyBot 正在操作 · 连按两次 Esc 停止",
  paused: "你在用电脑，MyBot 先停下了",
  ask: "要让 MyBot 接着做吗？",
  go: "接着做",
  stop: "停止",
};

export function startHelper(helperApp) {
  const helper = spawn(join(helperApp, "Contents/MacOS/mybot-helper"), [], {
    stdio: ["pipe", "pipe", "inherit"],
  });
  const waiting = new Map();
  const events = [];
  let started;
  const ready = new Promise((resolve) => {
    started = resolve;
  });
  createInterface({ input: helper.stdout }).on("line", (line) => {
    const message = JSON.parse(line);
    if (message.event === "ready") return started(message);
    if (message.event) return events.push({ ...message, seen: Date.now() });
    waiting.get(message.id)?.(message);
    waiting.delete(message.id);
  });
  let next = 1;
  const ask = (op, args = {}) =>
    new Promise((resolve) => {
      const id = next++;
      waiting.set(id, resolve);
      helper.stdin.write(`${JSON.stringify({ ...args, id, op })}\n`);
    });
  async function call(op, args) {
    const reply = await ask(op, args);
    if (!reply.ok) throw new Error(`${op} ${args?.do ?? ""}: ${reply.error}`);
    return reply;
  }
  return { ready, events, ask, call, quit: () => helper.stdin.end() };
}

/** 对着一个应用找控件、动手。 */
export function handsOn({ call }, app) {
  const nodes = async (more) => (await call("read", { app, ...more })).nodes;
  async function find(role, name, tries = 20) {
    for (let i = 0; i < tries; i++) {
      const found = (await nodes()).find(
        (node) =>
          node.role === role && (node.name === name || node.value === name),
      );
      if (found) return found;
      await sleep(100);
    }
    throw new Error(`no ${role} ${name}`);
  }
  const expect = ({ role, name, sub }) => ({ role, name, ...(sub && { sub }) });
  const act = (kind, node, more = {}) =>
    call("act", {
      app,
      do: kind,
      ...(node && { ref: node.ref, expect: expect(node) }),
      ...more,
    });
  return { nodes, find, expect, act };
}
