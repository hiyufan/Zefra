import assert from "node:assert/strict";
import test from "node:test";
import { compatibleImportData } from "../web/import.js";

function node(name, hash) {
  return {node: name, driver: "shoes", desired_sha256: hash, inbounds:[{tag:"office", protocol:"http", port:1080}]};
}
const original = [node("east","a"), node("west","b")];
const keys = original.map(n => JSON.stringify([n.node,"office","http",null,1080]));
const workspace = {
  machines: original.map(n => ({node:n.node,host:n.node+".example.org"})),
  reports: original.map(n => ({node:n.node})),
  clientDraft: {strategy:"latency", format:"mihomo", entries: Object.fromEntries(keys.map(k => [k,{checked:true}]))},
};
const review = nodes => ({nodes, fleet:{chains:[]}});

test("reimport keeps reports and the client draft when effective nodes match", () => {
  const result = compatibleImportData(workspace, original, review([...original].reverse()));
  assert.deepEqual(result,{allCompatible:true, ...workspace});
});
test("changed, renamed, and removed nodes cannot inherit data by port or name alone", () => {
  for (const nodes of [[original[0],node("west","changed")], [original[0],node("north","b")], [original[0]], [original[0],{...original[1],driver:"xray"}]]) {
    const result=compatibleImportData(workspace,original,review(nodes));
    assert.equal(result.allCompatible,false);
    assert.deepEqual(result.machines,[workspace.machines[0]]);
    assert.deepEqual(result.reports,[{node:"east"}]);
    assert.deepEqual(Object.keys(result.clientDraft.entries),[keys[0]]);
  }
});
