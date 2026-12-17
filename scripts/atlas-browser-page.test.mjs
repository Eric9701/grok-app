import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { JSDOM } from "jsdom";

const source = readFileSync(new URL("../src-tauri/src/browser_automation/page.js", import.meta.url), "utf8");

function fixture(html, origin = "http://localhost:5173") {
  const { window } = new JSDOM(html, { url: origin, runScripts: "outside-only" });
  const { document } = window;
  // jsdom has no layout engine. Stub hit testing, keeping the actual DOM and events.
  window.HTMLElement.prototype.getClientRects = () => [{ left: 0, top: 0, width: 50, height: 20 }];
  document.elementFromPoint = () => document.body.firstElementChild;
  const call = (name, args) => JSON.parse(window.eval(source.replace(
    "/*__GROK_CALL__*/", () => name + "(" + JSON.stringify({ origin, ...args }) + ")",
  )));
  const observe = (args) => call("grokObserve", args);
  const act = (snapshot, op, args) => call("grokAct", {
    ...snapshot.elements[0], doc: snapshot.doc, path: snapshot.path, op, ...args,
  });
  return { window, document, observe, act };
}

test("Enter reaches the exact field once and supports keyup listeners", () => {
  const { document, observe, act } = fixture('<input placeholder="Send to all SSH terminals">');
  const input = document.querySelector("input");
  const seen = [];
  for (const name of ["keydown", "keypress", "keyup"]) {
    input.addEventListener(name, e => seen.push([e.type, e.key, e.code, e.keyCode, e.which, e.bubbles]));
  }
  act(observe(), "fill", {text:"local test"});
  const result = act(observe(), "press", {expectedText:"local test"});
  assert.equal(result.dispatched, true);
  assert.equal(document.activeElement, input);
  assert.deepEqual(seen, ["keydown", "keypress", "keyup"].map(t => [t, "Enter", "Enter", 13, 13, true]));
  assert.equal(JSON.stringify(result).includes("local test"), false);
});

test("Enter never resends after a keydown handler clears the field", () => {
  const { document, observe, act } = fixture('<input value="demo">');
  const input = document.querySelector("input");
  const sent = [];
  for (const type of ["keydown", "keypress", "keyup"]) {
    input.addEventListener(type, () => { sent.push(input.value); input.value = ""; });
  }
  const args = {expectedText:"demo"};
  assert.equal(act(observe(), "press", args).dispatched, true);
  assert.deepEqual(sent, ["demo"]);
  assert.equal(act(observe(), "press", args).code, "STALE_REF");
});

test("Enter rejects an edited value or target replacement during focus", () => {
  for (const mutate of [
    node => { node.value = "changed"; },
    node => node.replaceWith(node.cloneNode(true)),
    node => { node.type = "password"; },
  ]) {
    const { document, observe, act } = fixture('<input value="demo">');
    const node = document.querySelector("input");
    node.onfocus = () => mutate(node);
    let pressed = 0;
    document.onkeydown = () => pressed++;
    assert.equal(act(observe(), "press", {expectedText:"demo"}).code, "STALE_REF");
    assert.equal(pressed, 0);
  }
});

test("Enter stays away from sensitive, read-only, multiline or mismatched fields", () => {
  for (const html of ['<input type="password" value="demo">', '<input readonly value="demo">',
    '<input disabled value="demo">', '<input value="edited">', '<textarea>demo</textarea>']) {
    const { document, observe, act } = fixture(html);
    let sent = false;
    document.onkeydown = () => { sent = true; };
    assert.equal(act(observe(), "press", {expectedText:"demo"}).ok, false);
    assert.equal(sent, false);
  }
});

test("an approved HTTPS page stays pinned to the exact host, scheme and effective port", () => {
  const { observe, act } = fixture('<input aria-label="Email">', "https://qa.example.org:443");
  const before = observe();
  assert.equal(act(before, "fill", { text: "ok" }).accepted, true);
  for (const origin of ["https://other.example.org:443", "http://qa.example.org:443", "https://qa.example.org:444"]) {
    assert.equal(observe({ origin }).code, "DOCUMENT_CHANGED");
    assert.equal(act(before, "fill", { origin, text: "bad" }).code, "DOCUMENT_CHANGED");
  }
});

test("a moved, visible sidebar link is clicked at its current layout without scrolling", () => {
  const { document, observe, act } = fixture('<a href="#models" aria-label="Models"><span></span></a>');
  const link = document.querySelector("a");
  const snap = observe();
  let clicks = 0;
  let scrolls = 0;
  link.onclick = (event) => { event.preventDefault(); clicks++; };
  link.scrollIntoView = () => { scrolls++; };
  link.getClientRects = () => [{ left: 10, top: 120, width: 160, height: 40 }];
  document.elementFromPoint = (x, y) => x === 90 && y === 140 ? link.firstElementChild : null;
  assert.equal(act(snap, "click").dispatched, true);
  assert.equal(scrolls, 0);
  assert.equal(clicks, 1);
});

test("an offscreen menu item scrolls only as far as needed, then is tested again", () => {
  const { document, window, observe, act } = fixture('<button aria-label="Models"></button>');
  const link = document.querySelector("button");
  let top = window.innerHeight + 50;
  let options;
  link.getClientRects = () => [{ left: 0, top, width: 100, height: 30 }];
  link.scrollIntoView = (value) => { options = value; top = 60; };
  document.elementFromPoint = (x, y) => y === 75 ? link : null;
  assert.equal(act(observe(), "click").dispatched, true);
  assert.equal(options.block, "nearest");
  assert.equal(options.behavior, "instant");
});

test("a covered or replaced menu target cannot receive a click after scrolling", () => {
  const { document, observe, act } = fixture('<button aria-label="Models"></button>');
  const link = document.querySelector("button");
  let clicks = 0;
  document.addEventListener("click", () => clicks++);
  document.elementFromPoint = () => document.body;
  link.scrollIntoView = () => {};
  assert.equal(act(observe(), "click").code, "NOT_INTERACTABLE");
  link.scrollIntoView = () => link.replaceWith(link.cloneNode(true));
  assert.equal(act(observe(), "click").code, "STALE_REF");
  assert.equal(clicks, 0);
});

test("a replacement button cannot inherit approval from a same-name node", () => {
  const { document, observe, act } = fixture('<button aria-label="Save"></button>');
  const before = observe();
  const button = document.querySelector("button");
  button.replaceWith(button.cloneNode(true));
  let clicks = 0;
  document.addEventListener("click", () => clicks++);
  assert.equal(act(before, "click").code, "STALE_REF");
  assert.equal(clicks, 0);
  assert.equal(act(observe(), "click").dispatched, true);
  assert.equal(clicks, 1);
});

test("route, form and origin changes invalidate the captured target", () => {
  const { window, observe, act, document } = fixture('<button aria-label="Save" form="s"></button><form id="s"></form>');
  const before = observe();
  document.querySelector("form").action = "/other";
  assert.equal(act(before, "click").code, "STALE_REF");
  window.history.pushState(null, "", "/?route=2");
  assert.equal(act(before, "click").code, "DOCUMENT_CHANGED");
  assert.equal(observe({origin:"http://localhost:9000"}).code, "DOCUMENT_CHANGED");
});

test("covered and sensitive textboxes cannot be filled", () => {
  const { document, observe, act } = fixture('<input aria-label="Email">');
  const input = document.querySelector("input");
  assert.equal(act(observe(), "fill", {text:"ok"}).accepted, true);
  document.elementFromPoint = () => document.body;
  assert.equal(act(observe(), "fill", {text:"bad"}).code, "NOT_INTERACTABLE");
  input.setAttribute("aria-label", "验证码");
  assert.equal(act(observe(), "fill", {text:"bad"}).code, "ACTION_DENIED");
  assert.equal(input.value, "ok");
});

test("an option must belong to the selected control", () => {
  const { observe, act } = fixture('<select aria-label="First"><option>A</option></select><select aria-label="Second"><option>A</option></select>');
  const snap = observe();
  const choose = (option) => act(snap, "select", {optionIndex:0, optionId:option.nodeId, optionName:option.name});
  assert.equal(choose(snap.elements[3]).code, "STALE_REF");
  assert.equal(choose(snap.elements[1]).accepted, true);
});

test("snapshots paginate past the first 80 nodes and skip hidden subtrees", () => {
  const { observe } = fixture('<section hidden><input></section>' + '<input>'.repeat(90));
  const first = observe();
  assert.equal(first.elements.length, 80);
  assert.equal(first.total, 90);
  const next = observe({offset:80});
  assert.equal(next.elements.length, 10);
  assert.equal(next.elements[0].nth, 80);
});
