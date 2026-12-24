// 编译验收用的测试台，只在 Mac 上用：node tests/fixtures/mac-app/build.mjs <放在哪>
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const out = process.argv[2];
if (process.platform !== "darwin" || !out) process.exit(1);
const source = fileURLToPath(new URL("main.swift", import.meta.url));
let first;
for (const [id, name] of [
  ["com.mybot.testbench", "测试台"],
  ["com.mybot.testbench.private", "私密测试台"],
]) {
  const contents = join(out, `${name}.app/Contents`);
  mkdirSync(join(contents, "MacOS"), { recursive: true });
  const binary = join(contents, "MacOS/testbench");
  if (first) copyFileSync(first, binary);
  else
    execFileSync(
      "xcrun",
      [
        "swiftc",
        "-O",
        "-swift-version",
        "5",
        "-target",
        `${process.arch === "arm64" ? "arm64" : "x86_64"}-apple-macos14.0`,
        "-module-cache-path",
        join(tmpdir(), "mybot-swift-cache"),
        source,
        "-o",
        binary,
      ],
      { stdio: "inherit" },
    );
  first ??= binary;
  writeFileSync(
    join(contents, "Info.plist"),
    `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>${id}</string>
<key>CFBundleName</key><string>${name}</string>
<key>CFBundleExecutable</key><string>testbench</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
`,
  );
  execFileSync("codesign", [
    "--force",
    "--sign",
    "-",
    "--identifier",
    id,
    join(out, `${name}.app`),
  ]);
}
