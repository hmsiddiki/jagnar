// Serves this folder on http://localhost:<port> (Stage K checks need a real site in the address bar).
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
const port = Number(process.argv[2] || 4791);
const dir = path.dirname(new URL(import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1"));
http
  .createServer((req, res) => {
    const name = path.basename(new URL(req.url, "http://x").pathname) || "shop.html";
    const file = path.join(dir, name);
    if (!name.endsWith(".html") || !fs.existsSync(file)) return res.writeHead(404).end("no");
    res.writeHead(200, { "content-type": "text/html; charset=utf-8" }).end(fs.readFileSync(file));
  })
  .listen(port, "127.0.0.1", () => console.log("serving on", port));
