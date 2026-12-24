// 编译“MyBot 助手”（操作电脑用），只在 Mac 上有用，需要系统自带的命令行工具。
// 源码没变就直接用上次编好的：授权是按这个程序的内容记的，重新编译会让用户重新授权一次。
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

if (process.platform !== "darwin") process.exit(0);

const root = fileURLToPath(new URL("..", import.meta.url));
const source = join(root, "native/mac");
const outDir = join(root, "build/mac-helper");
const app = join(outDir, "MyBot 助手.app");
const stamp = join(outDir, "source.sha256");
// 只编当前芯片时用，例如开发时；打包要两种都有。
const archs = process.argv.includes("--host-only")
  ? [process.arch === "arm64" ? "arm64" : "x86_64"]
  : ["arm64", "x86_64"];

const files = readdirSync(source)
  .filter((name) => name.endsWith(".swift") || name === "Info.plist")
  .sort();
const hash = createHash("sha256").update(archs.join());
for (const name of files)
  hash.update(name).update(readFileSync(join(source, name)));
const want = hash.digest("hex");
if (
  existsSync(app) &&
  existsSync(stamp) &&
  readFileSync(stamp, "utf8") === want
) {
  console.log("MyBot 助手：源码没变，用上次编好的");
  process.exit(0);
}

const work = join(outDir, "work");
rmSync(work, { recursive: true, force: true });
const contents = join(work, "MyBot 助手.app/Contents");
mkdirSync(join(contents, "MacOS"), { recursive: true });
mkdirSync(join(contents, "Resources"), { recursive: true });
const built = archs.map((arch) => {
  const out = join(work, arch);
  execFileSync(
    "xcrun",
    [
      "swiftc",
      "-O",
      "-swift-version",
      "5",
      "-target",
      `${arch}-apple-macos14.0`,
      // 固定放在一处，不会每次都重新写几百 MB 缓存。
      "-module-cache-path",
      join(tmpdir(), "mybot-swift-cache"),
      ...files
        .filter((name) => name.endsWith(".swift"))
        .map((name) => join(source, name)),
      "-o",
      out,
    ],
    { stdio: "inherit" },
  );
  return out;
});
const binary = join(contents, "MacOS/mybot-helper");
execFileSync("lipo", ["-create", ...built, "-output", binary]);
copyFileSync(join(source, "Info.plist"), join(contents, "Info.plist"));
copyFileSync(
  join(root, "build/icon.icns"),
  join(contents, "Resources/icon.icns"),
);
const made = join(work, "MyBot 助手.app");
execFileSync("codesign", [
  "--force",
  "--sign",
  "-",
  "--identifier",
  "com.mybot.helper",
  made,
]);
execFileSync("codesign", ["--verify", "--strict", made]);
rmSync(app, { recursive: true, force: true });
renameSync(made, app);
rmSync(work, { recursive: true, force: true });
writeFileSync(stamp, want);
console.log(`MyBot 助手：编好了 ${app}`);
