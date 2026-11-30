import assert from "node:assert/strict";
import test from "node:test";
import { inboundAccess, removeResource, updateResource } from "../web/network.js";

const node = {
  inbounds: [{ protocol: "http", port: 8080 }],
  outbounds: [{ tag: "exit", protocol: "socks5", host: "office", port: 1080 }],
  routes: [{ inbound: "in-8080", outbound: "exit" }],
};

test("renaming a resource updates the candidate's route references", () => {
  for (const [kind, field] of [["inbounds", "inbound"], ["outbounds", "outbound"]]) {
    const edited = updateResource(node, kind, 0, { ...node[kind][0], tag: " renamed " });
    assert.equal(edited[kind][0].tag, "renamed");
    assert.equal(edited.routes[0][field], "renamed");
  }
  assert.deepEqual(node.routes, [{ inbound: "in-8080", outbound: "exit" }]);
});

test("removing the last inbound or a referenced resource is rejected", () => {
  assert.throws(() => removeResource(node, "inbounds", 0, 1), /保留一个入站/);
  assert.throws(() => removeResource(node, "outbounds", 0, 1), /路由仍在使用/);
  const unrouted = removeResource(node, "routes", 0, 1);
  assert.equal(removeResource(unrouted, "inbounds", 0, 2).inbounds.length, 0);
  assert.equal(node.routes.length, 1);
});

test("firewall guidance follows the listener scope and selected TCP port", () => {
  for (const listen of ["127.0.0.2", "::1", "0:0:0:0:0:0:0:1", "::ffff:127.0.0.1"]) {
    assert.match(inboundAccess(listen, 8123), /TCP 8123 仅供本机/);
  }
  for (const listen of ["0.0.0.0", "::", "10.0.0.5"]) {
    assert.match(inboundAccess(listen, 8123, "上一跳 relay 的实际出口 IP"), /TCP 8123.*仅允许上一跳 relay/);
  }
  assert.equal(inboundAccess("", 8123), "");
  assert.equal(inboundAccess("10.0.0.5", NaN), "");
});
