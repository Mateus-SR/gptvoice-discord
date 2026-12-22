import assert from "node:assert/strict";
import fs from "node:fs";
import vm from "node:vm";
import test from "node:test";

const source = fs.readFileSync(new URL("../src/browser/speaker-composer.js", import.meta.url), "utf8");
const url = "https://chatgpt.com/c/abc";
const message = 'hiroshi: Olá! "Teste" {literal}';

function setup({ draft = "", page = url, muted = false, muteLabel = "Unmute microphone", sendAvailable = true } = {}) {
  let clicks = 0;
  const visible = {
    disabled: false,
    getAttribute: () => null,
    getBoundingClientRect: () => ({ width: 100, height: 20 })
  };
  const button = { ...visible, click() { clicks++; composer.innerText = ""; } };
  const mute = { ...visible, getAttribute: name => name === "aria-label" ? muteLabel : null };
  const composer = {
    ...visible, tagName: "DIV", isContentEditable: true, innerText: draft,
    focus() { document.activeElement = this; },
    closest: () => ({ querySelectorAll: () => sendAvailable ? [button] : [] })
  };
  const document = {
    activeElement: null,
    querySelector: selector => selector === "#prompt-textarea" ? composer : null,
    querySelectorAll: () => muted ? [mute] : []
  };
  const run = vm.runInNewContext(source, {
    document, location: { origin: new URL(page).origin, href: page },
    getComputedStyle: () => ({ display: "block", visibility: "visible" })
  });
  return { run, composer, clicks: () => clicks };
}

test("focuses an empty composer and only submits the exact labeled text", () => {
  const { run, composer, clicks } = setup();
  assert.equal(run("prepare", url, message), "ready");
  composer.innerText = message;
  assert.equal(run("send", url, message), "clicked");
  assert.equal(clicks(), 1);
  assert.equal(run("check", url, message), "cleared");
  assert.equal(run("send", url, message), "text-changed");
  assert.equal(clicks(), 1);
});

test("preserves a manual draft and refuses to send changed text", () => {
  const { run, clicks } = setup({ draft: "Unsent manual text" });
  assert.equal(run("prepare", url, message), "draft-present");
  assert.equal(run("send", url, message), "text-changed");
  assert.equal(clicks(), 0);
});

test("does not send while muted, on a different thread, or with no send button", () => {
  const muted = setup({ muted: true, draft: message });
  assert.equal(muted.run("send", url, message), "muted");
  const different = setup({ page: "https://chatgpt.com/c/other", draft: message });
  assert.equal(different.run("send", url, message), "wrong-page");
  const noButton = setup({ draft: message, sendAvailable: false });
  assert.equal(noButton.run("send", url, message), "send-unavailable");
  assert.equal(muted.clicks() + different.clicks() + noButton.clicks(), 0);
});


test("rejects muted English and Portuguese Voice controls", () => {
  for (const label of ["Turn on the microphone", "Ativar o microfone", "Reativar microfone", "Ligar microfone"]) {
    const { run, clicks } = setup({ muted: true, muteLabel: label, draft: message });
    assert.equal(run("send", url, message), "muted", label);
    assert.equal(clicks(), 0);
  }
});
