import assert from "node:assert/strict";
import {EventEmitter} from "node:events";
import {createServer as httpServer} from "node:http";
import {syncBuiltinESMExports} from "node:module";
import net from "node:net";
import test from "node:test";
import {loopbackPort} from "./targets.mjs";

test("HTTP fixture allocation retires fetch-blocked candidates before returning a port", async t => {
  const original = net.createServer;
  const candidates = [1720, 10080, 4190, 6679, 49152];
  const closed = [];
  net.createServer = () => {
    const port = candidates.shift();
    assert.notEqual(port, undefined, "Unexpected extra allocation");
    const server = new EventEmitter();
    server.listen = (requested, host) => {
      assert.equal(requested, 0);
      assert.equal(host, "127.0.0.1");
      queueMicrotask(() => server.emit("listening"));
      return server;
    };
    server.address = () => ({port});
    server.close = callback => { closed.push(port); callback(); };
    return server;
  };
  syncBuiltinESMExports();
  t.after(() => { net.createServer = original; syncBuiltinESMExports(); });
  assert.equal(await loopbackPort(), 49152);
  assert.deepEqual(closed, [1720, 10080, 4190, 6679, 49152]);
});

test("allocated fixture port serves an actual loopback fetch", async t => {
  const port = await loopbackPort();
  assert.notEqual(port, 15169);
  const server = httpServer((request, response) => response.end("owned fixture"));
  t.after(() => new Promise((resolve, reject) => server.close(error => error ? reject(error) : resolve())));
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(port, "127.0.0.1", resolve);
  });
  const response = await fetch("http://127.0.0.1:" + port);
  assert.equal(await response.text(), "owned fixture");
});
