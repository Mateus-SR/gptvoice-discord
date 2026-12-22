import assert from "node:assert/strict";
import fs from "node:fs";
import vm from "node:vm";
import test from "node:test";

// Exercise the actual page-state probe used by the Rust browser session.
const rust = fs.readFileSync(new URL("../src-tauri/src/browser.rs", import.meta.url), "utf8");
const source = rust.split("async fn evaluate_state(")[1].match(/r#"([\s\S]+?)"#/)[1];

function state(...labels) {
  const controls = labels.map(label => ({
    getAttribute: name => (name === "aria-label" || name === "title") ? label : null,
    textContent: "",
  }));
  return vm.runInNewContext(source, {
    document: {
      title: "ChatGPT",
      querySelectorAll: selector => selector === 'button,[role="button"]' ? controls :
        selector === 'textarea,[contenteditable="true"]' ? [{ getAttribute: () => null }] : [],
    },
    location: { href: "https://chatgpt.com/c/test" },
    getComputedStyle: () => ({ display: "block", visibility: "visible" }),
  });
}

test("English Voice labels detect live and muted microphones, including duplicated labels", () => {
  for (const label of ["Mute", "Mute microphone", "Turn off the microphone"]) {
    const result = state("End voice", label);
    assert.equal(result.voice_mode_active, true, label);
    assert.equal(result.chatgpt_mic_muted, false, label);
  }
  for (const label of ["Unmute", "Unmute microphone", "Turn on the microphone"]) {
    const result = state("End voice", label);
    assert.equal(result.voice_mode_active, true, label);
    assert.equal(result.chatgpt_mic_muted, true, label);
  }
});

test("Portuguese Voice controls detect live and muted microphones", () => {
  for (const [label, muted] of [["Silenciar microfone", false], ["Desativar o microfone", false], ["Ativar o microfone", true]]) {
    const result = state("Encerrar modo de voz", label);
    assert.equal(result.voice_mode_active, true, label);
    assert.equal(result.chatgpt_mic_muted, muted, label);
  }
});

test("ordinary chat and unknown microphone state stay distinguishable", () => {
  const ordinary = state("Start voice");
  assert.equal(ordinary.voice_mode_active, false);
  assert.equal(ordinary.chatgpt_mic_muted, null);
  const unknown = state("End voice");
  assert.equal(unknown.voice_mode_active, true);
  assert.equal(unknown.chatgpt_mic_muted, null);
});
