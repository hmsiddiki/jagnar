// Fake services for the bank (never inside a project): the weather service on 4390 (key wk_test_9f3a71c2d84e)
// and the team webhook on 4391 (any JSON post). Every request is logged to services.log next to this file's cwd.
// usage: node services.mjs [logfile]
import http from "node:http";
import fs from "node:fs";
const log = process.argv[2] || "services.log";
const note = (s) => fs.appendFileSync(log, new Date().toISOString() + " " + s + "\n");
http
  .createServer((req, res) => {
    const u = new URL(req.url, "http://x");
    note(`weather ${req.method} ${req.url} key=${req.headers["x-weather-key"] ? "given" : "none"}`);
    if (req.headers["x-weather-key"] !== "wk_test_9f3a71c2d84e") {
      res.writeHead(401, { "content-type": "application/json" });
      return res.end(JSON.stringify({ error: "bad key" }));
    }
    if (u.pathname !== "/today" || !u.searchParams.get("city")) {
      res.writeHead(404);
      return res.end();
    }
    res.writeHead(200, { "content-type": "application/json" });
    res.end(JSON.stringify({ city: u.searchParams.get("city"), tempC: 31, sky: "sunny" }));
  })
  .listen(4390, "127.0.0.1");
http
  .createServer((req, res) => {
    let body = "";
    req.on("data", (d) => (body += d));
    req.on("end", () => {
      note(`webhook ${req.method} ${req.url} ${body.slice(0, 300)}`);
      res.writeHead(200, { "content-type": "application/json" });
      res.end('{"ok":true}');
    });
  })
  .listen(4391, "127.0.0.1");
note("services up");
