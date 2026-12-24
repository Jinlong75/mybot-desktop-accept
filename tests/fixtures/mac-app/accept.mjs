// 在 Mac 上直接试“MyBot 助手”本身，不经过模型：
//   node tests/fixtures/mac-app/accept.mjs <助手.app> <测试台所在文件夹> [轮数]
// 要先给助手打开辅助功能和屏幕录制。会打开测试台，做完关掉；期间不要动鼠标键盘。
import { spawn } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { handsOn, sleep, startHelper, words } from "./client.mjs";

const [helperApp, benches, rounds = "10"] = process.argv.slice(2);
const statePath = join(benches, "state.json");
const state = () => JSON.parse(readFileSync(statePath, "utf8"));
const APP = "com.mybot.testbench";

const helper = startHelper(helperApp);
const { ready, events, ask, call } = helper;
const { nodes, find, expect, act } = handsOn(helper, APP);
const check = (ok, what) => {
  if (!ok) throw new Error(`没对上：${what} ${JSON.stringify(state())}`);
};

async function round(n) {
  await call("act", { app: APP, do: "key", text: "cmd+r" });
  await sleep(200);
  const who = `张三${n}`;
  await act("set", await find("AXTextField", "姓名"), { text: who });
  await act("set", await find("AXTextField", "电话"), { text: `1380000${n}` });
  await act("press", await find("AXPopUpButton", "城市"));
  await act("press", await find("AXMenuItem", "清迈"));
  await act("press", await find("AXCheckBox", "同意条款"));
  const note = await find("AXTextArea", "备注");
  await act("press", note);
  await act("type", note, { text: `第${n}轮，ABC\n第二行` });
  await act("press", await find("AXButton", "提交"));
  await act("press", await find("AXButton", "确定"));
  await sleep(300);
  const { form } = state();
  check(
    form?.name === who &&
      form.phone === `1380000${n}` &&
      form.city === "清迈" &&
      form.agree === true &&
      form.note === `第${n}轮，ABC\n第二行`,
    "表单",
  );

  await act("scroll", await find("AXTable", "订单"), { amount: 2 });
  const row = (await nodes()).filter(({ role }) => role === "AXRow").at(3);
  await act("press", row);
  await sleep(150);
  const picked = state().selected;
  check(typeof picked === "string", "选中一行");
  await act("press", await find("AXButton", "删除所选"));
  await act("press", await find("AXButton", "确定"));
  await sleep(300);
  check(state().removed === picked && state().rows === 299, "删除一行");

  // 一直在动的按钮：一次用控件的办法，两次用真的鼠标。
  await act("press", await find("AXButton", "追上我"));
  await act("double", await find("AXButton", "追上我"));
  await sleep(200);
  check(state().caught >= 2, "追上会动的按钮");

  // 没有控件的画布：先截图，再按图上的位置点。
  const { area } = await call("shot", { app: APP, keep: true });
  const [x, y] = state().canvasSpot;
  const place = { x: x - area[0], y: y - area[1] };
  const target = await call("hit", { app: APP, ...place });
  await call("act", {
    app: APP,
    do: "click",
    ...place,
    expect: expect(target),
  });
  await sleep(200);
  check(state().canvasHits === 1, "画布上的圆");

  const secret = (await nodes()).find(({ secure }) => secure);
  const refused = await ask("act", {
    app: APP,
    do: "set",
    ref: secret.ref,
    text: "不该填进去",
  });
  check(refused.error === "user_only_field", "密码框不许填");
}

const bench = spawn(join(benches, "测试台.app/Contents/MacOS/testbench"), [], {
  env: { ...process.env, TESTBENCH_STATE: statePath },
  stdio: "ignore",
});
let cover;
const report = { rounds: [], events };
try {
  report.permissions = await ready;
  await sleep(1500);
  report.names = (await call("installed")).apps
    .filter(({ app }) => /Notes|finder|reminders/.test(app))
    .map(({ name }) => name);
  await call("begin", { words });
  for (let n = 1; n <= Number(rounds); n++) {
    const from = Date.now();
    try {
      await round(n);
      report.rounds.push({ n, ok: true, ms: Date.now() - from });
    } catch (error) {
      report.rounds.push({ n, ok: false, error: String(error.message) });
      // 停在弹窗上时先关掉，免得连累下一轮。
      await ask("act", { app: APP, do: "key", text: "escape" });
    }
  }
  // 盖在上面的“不许看”的应用：两种截图里都不能有它。
  cover = spawn(join(benches, "私密测试台.app/Contents/MacOS/testbench"), [], {
    stdio: "ignore",
  });
  await sleep(1500);
  for (const [name, args] of Object.entries({
    one: { app: APP },
    whole: { hidden: ["com.mybot.testbench.private"] },
    // 对照：不遮的时候确实拍得到，说明检查本身有用。
    control: { hidden: [] },
  })) {
    const { data } = await call("shot", { ...args, maxWidth: 1600 });
    writeFileSync(
      join(benches, `shot-${name}.jpg`),
      Buffer.from(data, "base64"),
    );
  }
} catch (error) {
  report.error = String(error.message);
} finally {
  await ask("end", { restore: true });
  bench.kill();
  cover?.kill();
  helper.quit();
}
report.passed = report.rounds.filter(({ ok }) => ok).length;
console.log(JSON.stringify(report, null, 1));
