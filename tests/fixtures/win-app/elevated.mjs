// 助手是普通权限，测试台是管理员权限：node elevated.mjs <stage.exe> <mybot-helper.exe> <lab.exe>
// 自己要在管理员权限下运行。碰不了的窗口要说清楚，不能假装成功。
import { execFileSync, spawn } from "node:child_process";
import { readFileSync, rmSync } from "node:fs";
import { createInterface } from "node:readline";
import { setTimeout as wait } from "node:timers/promises";

const [stage, exe, lab] = process.argv.slice(2);
rmSync("app.log", { force: true });
const helper = spawn(stage, ["plain", exe], {
  stdio: ["pipe", "pipe", "inherit"],
});
helper.on("exit", (code) => console.log("助手退出了", code));
helper.stdin.on("error", (error) => console.log("写不进去", error.code));
const waiting = new Map();
const clock = () => new Date().toISOString().slice(14, 23);
let next = 1;
createInterface({ input: helper.stdout }).on("line", (line) => {
  console.log(clock(), "<", line.slice(0, 600));
  const message = JSON.parse(line);
  waiting.get(message.id)?.(message);
});
const call = (op, input = {}) =>
  new Promise((resolve) => {
    const id = next++;
    waiting.set(id, resolve);
    setTimeout(() => resolve({ ok: false, error: "TIMEOUT" }), 15_000);
    helper.stdin.write(`${JSON.stringify({ ...input, id, op })}\n`);
  });
let failed = 0;
const check = (name, ok) => {
  if (!ok) failed++;
  console.log(`${ok ? "通过" : "没过"}  ${name}`);
};

const bench = spawn(lab, [], { stdio: "ignore" });
await wait(3000);
const app = "lab.exe";
check(
  "读管理员窗口会说碰不了",
  (await call("read", { app })).error === "app_elevated",
);
check(
  "截管理员窗口会说碰不了",
  (await call("shot", { app, maxWidth: 800 })).error === "app_elevated",
);
await call("begin", {
  words: process.env.NO_WORDS
    ? {}
    : { working: "正在操作", paused: "先停下了" },
});
const front = await call("front");
check("看得出用户在用管理员窗口", front.app === app);
const done = await call("act", { app, do: "key", text: "enter" });
check(
  "管理员窗口在前面时不动手",
  done.ok === false && ["user_active", "app_elevated"].includes(done.error),
);
if (failed)
  console.log(
    execFileSync("tasklist", ["/v", "/fi", "SESSIONNAME ne x"])
      .toString()
      .split(/\r?\n/)
      .filter((line) => /mybot|stage|lab|Wer/i.test(line))
      .join("\n"),
  );
let written = "";
try {
  written = readFileSync("app.log", "utf8");
} catch {}
check("测试台什么都没收到", written === "");
await call("end", { restore: true });
bench.kill();
helper.stdin.end();
await wait(1500);
console.log(failed ? `${failed} 项没过` : "全部通过");
process.exit(failed ? 1 : 0);
