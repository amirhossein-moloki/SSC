// Minimal static server + Tauri invoke stub for UI QA. Dev-only; not bundled.
const http = require("node:http");
const fs = require("node:fs");
const path = require("node:path");

const ROOT = path.resolve(__dirname, "../..");
const UI = path.join(ROOT, "apps/ssc-app/ui");
const PORT = Number(process.env.SSC_HARNESS_PORT || 47890);

function pngFrame() {
  // 640x360 gradient generated once as a raw PNG via zlib (no deps).
  const zlib = require("node:zlib");
  const w = 640, h = 360;
  const raw = Buffer.alloc((w * 3 + 1) * h);
  for (let y = 0; y < h; y++) {
    raw[y * (w * 3 + 1)] = 0;
    for (let x = 0; x < w; x++) {
      const i = y * (w * 3 + 1) + 1 + x * 3;
      raw[i] = Math.round((x / w) * 90 + 20);
      raw[i + 1] = Math.round((y / h) * 120 + 30);
      raw[i + 2] = 160;
    }
  }
  const chunk = (type, data) => {
    const len = Buffer.alloc(4);
    len.writeUInt32BE(data.length);
    const body = Buffer.concat([Buffer.from(type), data]);
    const crcTable = [];
    for (let n = 0; n < 256; n++) {
      let c = n;
      for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
      crcTable[n] = c >>> 0;
    }
    let crc = 0xffffffff;
    for (const byte of body) crc = crcTable[(crc ^ byte) & 0xff] ^ (crc >>> 8);
    const crcBuf = Buffer.alloc(4);
    crcBuf.writeUInt32BE((crc ^ 0xffffffff) >>> 0);
    return Buffer.concat([len, body, crcBuf]);
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0);
  ihdr.writeUInt32BE(h, 4);
  ihdr[8] = 8;
  ihdr[9] = 2;
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", ihdr),
    chunk("IDAT", zlib.deflateSync(raw)),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

const FRAME = pngFrame();
let frameSeq = 0;

function serve(res, status, type, body) {
  res.writeHead(status, { "Content-Type": type, "Cache-Control": "no-store" });
  res.end(body);
}

const server = http.createServer((req, res) => {
  const url = new URL(req.url, `http://127.0.0.1:${PORT}`);
  if (url.pathname === "/" || url.pathname === "/index.html") {
    const html = fs
      .readFileSync(path.join(UI, "index.html"), "utf8")
      .replace(
        '<script type="module" src="main.js"></script>',
        '<script src="/harness-boot.js"></script>\n<script type="module" src="/main.js"></script>',
      );
    return serve(res, 200, "text/html; charset=utf-8", html);
  }
  if (url.pathname === "/main.js") {
    return serve(res, 200, "text/javascript; charset=utf-8", fs.readFileSync(path.join(UI, "main.js")));
  }
  if (url.pathname === "/harness-boot.js") {
    return serve(res, 200, "text/javascript; charset=utf-8", fs.readFileSync(path.join(__dirname, "harness-boot.js")));
  }
  if (url.pathname === "/sizes.html") {
    return serve(res, 200, "text/html; charset=utf-8", fs.readFileSync(path.join(__dirname, "sizes.html")));
  }
  if (url.pathname === "/frame" || url.pathname === "/remote") {
    const headers = {
      "Content-Type": "image/png",
      "Cache-Control": "no-store",
      "X-Frame-Seq": String(++frameSeq),
      "Access-Control-Allow-Origin": "*",
    };
    res.writeHead(200, headers);
    return res.end(FRAME);
  }
  return serve(res, 404, "text/plain", "not found");
});

server.listen(PORT, "127.0.0.1", () => {
  console.log(`SSC UI harness: http://127.0.0.1:${PORT}/`);
});
