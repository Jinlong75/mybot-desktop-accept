// 验收让位、停止、按住说话和三个系统自带应用。只在一次性的云端 Mac 上跑：会发出假的鼠标键盘事件。
//   node tests/fixtures/mac-app/live.mjs <助手.app> <测试台所在文件夹> <poke>
import { execFile, execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { promisify } from "node:util";
import { handsOn, sleep, startHelper, words } from "./client.mjs";

if (process.env.GITHUB_ACTIONS !== "true") throw new Error("只在云端 Mac 上跑");
const [helperApp, benches, poker] = process.argv.slice(2);
const run = promisify(execFile);
const poke = async (...args) =>
  Object.assign(
    {},
    ...(await run(poker, args.map(String))).stdout
      .split("\n")
      .filter(Boolean)
      .map((line) => JSON.parse(line)),
  );
const APP = "com.mybot.testbench";
const statePath = join(benches, "state.json");
const state = () => JSON.parse(readFileSync(statePath, "utf8"));
const helper = startHelper(helperApp);
const { ready, events, ask, call } = helper;
const hands = handsOn(helper, APP);
const report = {};
const check = (ok, what) => {
  if (!ok) throw new Error(`没对上：${what}`);
};
async function part(name, body) {
  try {
    report[name] = { ok: true, ...(await body()) };
  } catch (error) {
    report[name] = { ok: false, error: String(error.message) };
  }
  // 每一项从干净的状态开始。
  await ask("end", { restore: false });
  await sleep(300);
}
const event = async (name, from, ms = 6000) => {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    const found = events.find((e) => e.event === name && e.seen >= from);
    if (found) return found;
    await sleep(5);
  }
  throw new Error(`没有等到 ${name}`);
};

const bench = spawn(join(benches, "测试台.app/Contents/MacOS/testbench"), [], {
  env: { ...process.env, TESTBENCH_STATE: statePath },
  stdio: "ignore",
});
report.permissions = await ready;
await sleep(1500);

await part("让位", async () => {
  const times = [];
  for (let n = 0; n < 10; n++) {
    await call("begin", { words });
    await sleep(1200);
    const done = [];
    let refused;
    const working = (async () => {
      for (;;) {
        const from = Date.now();
        const node = (await hands.nodes()).find((x) => x.name === "追上我");
        const reply = await ask("act", {
          app: APP,
          do: "press",
          ref: node.ref,
          expect: hands.expect(node),
        });
        if (!reply.ok) {
          refused = reply.error;
          return;
        }
        done.push({ from, to: Date.now() });
      }
    })();
    await sleep(700 + n * 37);
    const { at } = await poke("mouse");
    const seen = await event("user", at - 50);
    await working;
    const caught = state().caught;
    await sleep(500);
    check(refused === "user_active", `停下的原因 ${refused}`);
    check(done.length > 0, "动鼠标之前确实在操作");
    check(state().caught === caught, "停下以后没有新动作");
    times.push({
      lag: Math.round(seen.lag * 10) / 10,
      wall: Math.round((seen.at - at) * 10) / 10,
    });
    await call("end", {});
    await sleep(100);
  }
  const worst = Math.max(...times.map(({ wall }) => wall));
  check(worst <= 200, `最慢 ${worst} 毫秒`);
  return { worst, times };
});

await part("停手后问一句", async () => {
  await call("begin", { words });
  await sleep(1200);
  const { at } = await poke("mouse");
  const quiet = await event("quiet", at);
  await run("screencapture", ["-x", join(benches, "screen-ask.png")]);
  await call("go");
  await hands.act("press", await hands.find("AXButton", "追上我"));
  return { waited: Math.round(quiet.seen - at) };
});

await part("连按两次 Esc", async () => {
  await call("begin", { words });
  await sleep(1200);
  const { at } = await poke("esc2");
  const stop = await event("stop", at);
  const node = await hands.find("AXButton", "追上我");
  const reply = await ask("act", { app: APP, do: "press", ref: node.ref });
  check(reply.error === "stopped", `停止以后还能动：${reply.error}`);
  await call("end", {});
  const after = Date.now();
  await poke("esc2");
  await poke("mouse");
  await sleep(500);
  check(
    !events.some((e) => e.seen >= after && ["stop", "user"].includes(e.event)),
    "不操作时不监听",
  );
  return { ms: Math.round(stop.seen - at) };
});

await part("边框不进截图", async () => {
  await call("begin", { words });
  await sleep(800);
  await run("screencapture", ["-x", join(benches, "screen-border.png")]);
  const { data } = await call("shot", { hidden: [], maxWidth: 1600 });
  writeFileSync(join(benches, "shot-border.jpg"), Buffer.from(data, "base64"));
});

await part("最前面的应用", async () => {
  await call("begin", { words });
  const note = await hands.find("AXTextArea", "备注");
  await hands.act("set", note, { text: "选中这一句" });
  // 测试台没有“编辑”菜单，cmd+a 不管用，用键盘从末尾选到开头。
  await hands.act("key", note, { text: "cmd+down" });
  await hands.act("key", null, { text: "cmd+shift+up" });
  const front = await call("front", { detail: APP, secret: "验证码" });
  check(front.title === "测试台", `标题 ${front.title}`);
  check(front.selected === "选中这一句", `选中 ${front.selected}`);
  const covered = await call("front", { detail: APP, secret: "备注" });
  check(!covered.selected, "只有用户能看的框不给");
  await call("end", {});
  const secret = (await hands.nodes()).find(({ secure }) => secure);
  const [x, y, w, h] = secret.frame;
  await poke("click", x + w / 2, y + h / 2);
  await sleep(300);
  const hidden = await call("front", { detail: APP, secret: "验证码" });
  check(!hidden.selected, "密码框不给");
});

await part("按住快捷键", async () => {
  const times = [];
  for (let n = 0; n < 5; n++) {
    const holding = poke("hold", 700);
    await sleep(250);
    const { held } = await call("hold", { keys: "alt+space", ms: 5000 });
    check(held === true, "看到按着");
    const { up } = await holding;
    const released = await event("released", up - 100);
    check(released.why === "up", released.why);
    times.push(Math.round(released.seen - up));
    await sleep(200);
  }
  return { times };
});
bench.kill();

/** 出错时把看到的东西留下来，方便查。 */
async function look(name, app, print) {
  const reply = await ask("read", { app });
  writeFileSync(join(benches, `${name}.json`), JSON.stringify(reply, null, 1));
  // 产物不一定拿得到，日志里也留一份简短的。
  if (print)
    for (const { role, name: label, value, focused } of reply.nodes ?? [])
      if (label || value || focused)
        console.error(role, label, value?.slice(0, 80) ?? "", focused ? "←" : "");
  await run("screencapture", ["-x", join(benches, `${name}.png`)]);
}
const real = (name, app, body) =>
  part(name, async () => {
    await call("begin", { words });
    try {
      const got = await body(handsOn(helper, app));
      await look(name, app);
      return got;
    } catch (error) {
      await look(name, app, true);
      throw error;
    }
  });
/** 第一次打开时的欢迎页，和问要不要开 iCloud 的弹窗。 */
async function welcome({ nodes, act }) {
  for (let i = 0; i < 6; i++) {
    const button = (await nodes()).find(
      ({ role, name }) =>
        role === "AXButton" &&
        /^(Continue|Not Now|Cancel|继续|以后|取消)$/.test(name),
    );
    if (button) await act("press", button);
    await sleep(1000);
  }
}

await real("访达", "com.apple.finder", async ({ act }) => {
  const place = join(homedir(), "Desktop", "周报");
  mkdirSync(place, { recursive: true });
  execFileSync("open", [place]);
  await sleep(2000);
  await act("key", null, { text: "cmd+shift+n" });
  await sleep(1200);
  await act("type", null, { text: "十二月" });
  await act("key", null, { text: "return" });
  await sleep(1000);
  check(existsSync(join(place, "十二月")), "文件夹建好了");
});

await real("备忘录", "com.apple.Notes", async (hand) => {
  await call("open", { app: "com.apple.Notes" });
  await sleep(4000);
  await welcome(hand);
  await hand.act("key", null, { text: "cmd+n" });
  await sleep(2000);
  await hand.act("type", null, { text: "周五交报告" });
  await sleep(1500);
  check(
    (await hand.nodes()).some(
      ({ role, value }) =>
        role === "AXTextArea" && value?.includes("周五交报告"),
    ),
    "备忘录里有这句话",
  );
});

await real("提醒事项", "com.apple.reminders", async (hand) => {
  await call("open", { app: "com.apple.reminders" });
  await sleep(4000);
  await welcome(hand);
  await hand.act("key", null, { text: "cmd+n" });
  await sleep(1500);
  await hand.act("type", null, { text: "给张三回电话" });
  await hand.act("key", null, { text: "return" });
  await sleep(1500);
  check(
    (await hand.nodes()).some(({ name, value }) =>
      `${name} ${value}`.includes("给张三回电话"),
    ),
    "提醒事项里有这一条",
  );
});

helper.quit();
console.log(JSON.stringify(report, null, 1));
