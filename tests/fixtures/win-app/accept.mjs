// 在真的 Windows 上把助手的每样本事走一遍：node accept.mjs <mybot-helper.exe> <lab.exe> [放截图的文件夹]
// 期间别碰鼠标键盘。全部通过退出码是 0。
import { spawn } from "node:child_process";
import {
  appendFileSync,
  mkdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as wait } from "node:timers/promises";

const [exe, lab, out] = process.argv.slice(2);
const APP = "lab.exe";
rmSync("app.log", { force: true });
const said = () => {
  try {
    return readFileSync("app.log", "utf8")
      .replace(/^\ufeff/, "")
      .trim()
      .split(/\r?\n/);
  } catch {
    return [];
  }
};

const helper = spawn(exe, [], { stdio: ["pipe", "pipe", "inherit"] });
// 来回说了什么全记下来，没过的时候不用再跑一遍才知道原因。
if (out) mkdirSync(out, { recursive: true });
const note = (way, line) =>
  out &&
  appendFileSync(
    join(out, "calls.log"),
    `${new Date().toISOString().slice(14, 23)} ${way} ${line.slice(0, 6000)}\n`,
  );
const waiting = new Map();
const events = [];
let next = 1;
createInterface({ input: helper.stdout }).on("line", (line) => {
  note("<", line);
  const message = JSON.parse(line);
  if (message.event) events.push(message);
  waiting.get(message.id)?.(message);
});
const call = (op, input = {}) =>
  new Promise((resolve) => {
    const id = next++;
    const timer = setTimeout(
      () => resolve({ ok: false, error: "TIMEOUT" }),
      25_000,
    );
    waiting.set(id, (message) => {
      clearTimeout(timer);
      resolve(message);
    });
    const line = JSON.stringify({ ...input, id, op });
    note(">", line);
    helper.stdin.write(`${line}\n`);
  });

let failed = 0;
const check = (name, ok, seen) => {
  if (!ok) failed++;
  console.log(
    `${ok ? "通过" : "没过"}  ${name}${ok ? "" : `  看到的：${JSON.stringify(seen)?.slice(0, 1500)}`}`,
  );
};
const until = async (done, times = 40) => {
  for (let i = 0; i < times; i++) {
    const value = await done();
    if (value) return value;
    await wait(100);
  }
};

const bench = spawn(lab, [], { stdio: "ignore" });
await until(async () =>
  (await call("running")).apps?.some(({ app }) => app === APP),
);
let look = await call("read", { app: APP });
const find = (role, name) =>
  look.nodes?.find((node) => node.role === role && node.name === name);
const act = async (input) => {
  const { ref } = input;
  const seen = ref ? await call("inspect", { app: APP, ref }) : undefined;
  return call("act", {
    app: APP,
    ...input,
    ...(seen?.ok && {
      expect: {
        role: seen.role,
        name: seen.name,
        ...(seen.sub && { sub: seen.sub }),
      },
    }),
  });
};
const print = () =>
  look.nodes
    ?.map(
      (node) =>
        `${"  ".repeat(node.depth)}${node.ref} ${node.role} “${node.name}” ${node.value ?? ""}`,
    )
    .join("\n");
console.log(print() ?? look);

check("读到窗口标题", look.windows?.[0]?.title === "测试台", look.windows);
const send = find("AXButton", "发送");
const pin = find("AXCheckBox", "置顶");
const texts = look.nodes?.filter(({ role }) => /^AXText/.test(role)) ?? [];
const title = texts.find(({ role }) => role === "AXTextField");
const body = texts.find(({ role }) => role === "AXTextArea");
const secret = texts.find(({ secure }) => secure);
check("读到按钮、勾选框、两种输入框", send && pin && title && body, texts);
check("正文读得到", body?.value === "原来的字", body);
check(
  "密码框认得出，内容不外传",
  secret && !JSON.stringify(look).includes("hunter2"),
  secret,
);
const first = find("AXRow", "联系人 1");
check("列表的行读得到", first, look.nodes?.slice(-8));
const again = await call("read", { app: APP });
check(
  "再读一遍编号不变",
  again.nodes?.find(({ name }) => name === "发送")?.ref === send?.ref,
);
check(
  "没开始就动手会被拒绝",
  (await act({ do: "press", ref: send?.ref })).error === "not_started",
);

await call("begin", {
  words: {
    working: "MyBot 正在操作 · 连按两次 Esc 停止",
    paused: "你在用电脑，MyBot 先停下了",
    ask: "要让 MyBot 接着做吗？",
    go: "接着做",
    stop: "停止",
  },
});
await wait(1200);
let done = await act({ do: "press", ref: send?.ref });
check("按按钮", done.ok && said().includes("sent 1"), [done, said()]);
await wait(300);
check("一次只按一下", !said().includes("sent 2"), said());
done = await act({ do: "press", ref: pin?.ref });
check("勾选", done.ok && said().includes("pin on"), [done, said()]);
done = await act({ do: "set", ref: body?.ref, text: "第一行\n第二行 😀" });
look = await call("read", { app: APP });
const now = () => look.nodes?.find(({ ref }) => ref === body?.ref)?.value;
check(
  "换掉整个内容",
  done.ok && now()?.replaceAll("\r\n", "\n") === "第一行\n第二行 😀",
  [done, now()],
);
done = await act({ do: "type", ref: title?.ref, text: "晚上七点见 abc" });
look = await call("read", { app: APP });
check(
  "用键盘打字",
  done.ok &&
    look.nodes?.find(({ ref }) => ref === title?.ref)?.value ===
      "晚上七点见 abc",
  [done, look.nodes?.find(({ ref }) => ref === title?.ref)],
);
done = await act({ do: "type", ref: secret?.ref, text: "x" });
check("密码框不替用户填", done.error === "user_only_field", done);
done = await act({ do: "press", ref: first?.ref });
check("选中一行", done.ok && said().includes("pick 1"), [done, said()]);
look = await call("read", { app: APP });
check("看得出选中的是谁", find("AXRow", "联系人 1")?.selected, first);
done = await act({ do: "double", ref: first?.ref });
check("双击", done.ok && said().includes("double"), [done, said()]);
done = await act({ do: "menu", ref: first?.ref });
check("右键", done.ok && said().includes("context"), [done, said()]);
done = await act({ do: "scroll", ref: first?.ref, amount: 2 });
look = await call("read", { app: APP });
check("滚动", done.ok && !find("AXRow", "联系人 1"), done);

const menus = await call("read", { app: APP, menus: true });
const file = menus.nodes?.find(({ name }) => /^文件/.test(name));
check("菜单栏", file, menus);
const kind = await call("inspect", { app: APP, ref: file?.ref });
check("菜单栏上的项算“看”", kind.role === "AXMenuBarItem", kind);
await act({ do: "press", ref: file?.ref });
look = await call("read", { app: APP });
const made = look.menu?.find(({ name }) => /^新建/.test(name));
check("点开的菜单读得到", made, look.menu);
done = await act({ do: "press", ref: made?.ref });
check("点菜单项", done.ok && said().includes("menu new"), [done, said()]);

look = await call("read", { app: APP });
done = await act({ do: "press", ref: find("AXButton", "删除全部")?.ref });
await wait(500);
look = await call("read", { app: APP });
const cancel = look.nodes?.find(
  ({ role, name }) => role === "AXButton" && /取消|Cancel/i.test(name),
);
const inside = await call("inspect", { app: APP, ref: cancel?.ref });
check("弹窗不会卡住，读得到它问什么", /永久删除/.test(inside.dialog ?? ""), [
  done,
  inside,
]);
check("知道回车会按哪个按钮", /取消|Cancel/i.test(inside.submit ?? ""), inside);
await act({ do: "press", ref: cancel?.ref });
check("关掉弹窗", await until(() => said().includes("dialog 2")), said());

const shot = await call("shot", {
  app: APP,
  maxWidth: 1600,
  keep: true,
  scan: true,
});
check("截图", shot.ok && shot.data.length > 5000, {
  ...shot,
  data: shot.data?.length,
});
if (out && shot.data)
  writeFileSync(join(out, "shot.jpg"), Buffer.from(shot.data, "base64"));
look = await call("read", { app: APP });
const [bx, by, bw, bh] = find("AXButton", "发送")?.frame ?? [];
const place = {
  x: bx + bw / 2 - shot.area?.[0],
  y: by + bh / 2 - shot.area?.[1],
};
const hit = await call("hit", { app: APP, ...place });
check("图上的位置对得到按钮", hit.name === "发送", hit);
const count = said().filter((line) => /^sent/.test(line)).length;
done = await call("act", { app: APP, do: "click", ...place });
check(
  "按图上的位置点",
  done.ok && said().filter((line) => /^sent/.test(line)).length === count + 1,
  [done, said()],
);
check(
  "自己的动作不会被当成用户在动",
  !events.some(({ event }) => event === "user"),
  events,
);

const ahead = await call("front");
check("知道用户在用哪个应用", ahead.app === APP, ahead);
const detail = await call("front", { detail: APP, secret: "密码" });
check("窗口标题", detail.title === "测试台", detail);
// 别的程序发来一下按键（F15，没有应用会理它），要当成用户在动。
spawn(
  "powershell",
  [
    "-NoProfile",
    "-Command",
    "Add-Type -A System.Windows.Forms; [Windows.Forms.SendKeys]::SendWait('{F15}')",
  ],
  { stdio: "ignore", windowsHide: true },
);
check(
  "别人按了键就停手",
  (await until(() => events.some(({ event }) => event === "user"), 100)) &&
    (await act({ do: "press", ref: send?.ref })).error === "user_active",
  events,
);
await call("end", { restore: true });
check(
  "收起以后不能再动手",
  (await act({ do: "press", ref: send?.ref })).error === "not_started",
);
const installed = await call("installed");
check("装了哪些应用", installed.apps?.length > 3, installed);
const open = await call("open", { app: "notepad.exe" });
console.log("打开记事本", open);

bench.kill();
helper.stdin.end();
const code = await new Promise((resolve) => {
  helper.once("exit", resolve);
  setTimeout(() => resolve("没有退出"), 4000);
});
check("MyBot 退出时助手跟着退", code === 0, code);
console.log(failed ? `${failed} 项没过` : "全部通过");
process.exit(failed ? 1 : 0);
