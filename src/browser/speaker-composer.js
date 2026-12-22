// Evaluated in the existing ChatGPT browser through CDP. No private API calls.
((action, expectedUrl, expectedText) => {
  if (location.origin !== "https://chatgpt.com" || location.href !== expectedUrl) return "wrong-page";
  const visible = (element) => {
    if (!element || element.disabled || element.getAttribute("aria-hidden") === "true") return false;
    const rect = element.getBoundingClientRect();
    const style = getComputedStyle(element);
    return rect.width > 0 && rect.height > 0 && style.display !== "none" && style.visibility !== "hidden";
  };
  const composer = document.querySelector("#prompt-textarea");
  if (!visible(composer) || !(composer.isContentEditable || composer.tagName === "TEXTAREA")) return "missing-composer";
  const current = () => (composer.isContentEditable ? composer.innerText : composer.value).trim();
  const labelsOf = (el) => [el.getAttribute("aria-label"), el.getAttribute("title"), el.textContent]
    .map(value => String(value || "").replace(/\s+/g, " ").trim());
  const controls = [...document.querySelectorAll("button,[role=button]")].filter(visible);
  const muted = controls.some(el => labelsOf(el).some(label => /^(?:(?:turn on (?:the )?(?:microphone|mic)|unmute(?: (?:the )?(?:microphone|mic))?)|(?:ativar|reativar|ligar|dessilenciar) (?:o )?microfone)$/i.test(label)));
  if (muted) return "muted";

  if (action === "prepare") {
    if (current()) return "draft-present";
    composer.focus();
    return document.activeElement === composer ? "ready" : "not-focused";
  }
  if (action === "send") {
    if (current() !== expectedText) return "text-changed";
    // Scope to the composer's own form whenever it has one.
    const form = composer.closest("form") || document;
    const buttons = [...form.querySelectorAll('button[data-testid="send-button"],button[aria-label="Send prompt"],button[aria-label="Send message"],button[aria-label="Enviar mensagem"],button[aria-label="Enviar prompt"]')].filter(visible);
    if (buttons.length !== 1) return "send-unavailable";
    buttons[0].click();
    return "clicked";
  }
  if (action === "check") return current() === expectedText ? "still-draft" : "cleared";
  return "unknown-action";
})
