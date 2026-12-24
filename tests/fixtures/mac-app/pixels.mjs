// 数一张图里有多少洋红色、多少边框蓝色：node pixels.mjs <图片>…（只在 Mac 上，用系统自带的 sips 解码）
import { execFileSync } from "node:child_process";
import { readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";

const out = {};
for (const file of process.argv.slice(2)) {
  const bmp = join(tmpdir(), `${basename(file)}.bmp`);
  execFileSync("sips", ["-s", "format", "bmp", file, "--out", bmp], {
    stdio: "ignore",
  });
  const data = readFileSync(bmp);
  rmSync(bmp);
  const start = data.readUInt32LE(10);
  const width = data.readInt32LE(18);
  const height = Math.abs(data.readInt32LE(22));
  const bytes = data.readUInt16LE(28) / 8;
  const stride = Math.ceil((width * bytes) / 4) * 4;
  let magenta = 0;
  let edge = 0;
  for (let y = 0; y < height; y++)
    for (let x = 0; x < width; x++) {
      const at = start + y * stride + x * bytes;
      const [b, g, r] = data.subarray(at, at + 3);
      if (r > 200 && g < 80 && b > 200) magenta++;
      // 最左边两列：边框在的话整列都是蓝的。
      if (x < 2 && b > 180 && b - r > 80) edge++;
    }
  out[basename(file)] = {
    width,
    height,
    magenta,
    edge: Math.round((edge / (2 * height)) * 100) / 100,
  };
}
console.log(JSON.stringify(out, null, 1));
