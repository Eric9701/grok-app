(function () {
  "use strict";
  // A new document or SPA route starts a fresh identity table. Never put
  // host credentials, inputs or full URLs in the script result.
  function sameOrigin(expected) {
    const port = location.port || (location.protocol === "https:" ? "443" : "80");
    return location.protocol + "//" + location.hostname + ":" + port === expected;
  }

  function registry() {
    let state = window.__atlasBrowserNodes;
    if (!state || state.route !== location.href) {
      state = { route: location.href, doc: String(Date.now()) + Math.random().toString(36).slice(2),
        nodes: new WeakMap(), next: 1 };
      window.__atlasBrowserNodes = state;
    }
    return state;
  }

  function identity(node) {
    const state = registry();
    let entry = state.nodes.get(node);
    const form = node.form || node.closest("form");
    const target = [node.type, node.href, node.formAction, form && form.action,
      form && form.method, node.tagName === "OPTION" ? node.value : ""].join("\n");
    if (!entry || entry.form !== form || entry.target !== target) {
      entry = { id: state.next++, form: form, target: target };
      state.nodes.set(node, entry);
    }
    return entry.id;
  }

  function clip(value, max) {
    const text = String(value || "").replace(/\s+/g, " ").trim();
    const chars = Array.from(text);
    if (chars.length <= max) return text;
    return chars.slice(0, max).join("");
  }

  function roleOf(el) {
    const explicit = (el.getAttribute("role") || "").trim().toLowerCase();
    if (explicit) return explicit;
    const tag = el.tagName.toLowerCase();
    if (tag === "a" && el.hasAttribute("href")) return "link";
    if (tag === "button") return "button";
    if (tag === "textarea") return "textbox";
    if (tag === "select") return "combobox";
    if (tag === "option") return "option";
    if (tag === "tr") return "row";
    if (/^h[1-6]$/.test(tag)) return "heading";
    if (tag === "input") {
      const kind = (el.getAttribute("type") || "text").toLowerCase();
      if (kind === "hidden") return "";
      if (kind === "checkbox") return "checkbox";
      if (kind === "radio") return "radio";
      if (kind === "button" || kind === "submit" || kind === "reset" || kind === "image") {
        return "button";
      }
      return "textbox";
    }
    return "";
  }

  function hidden(el) {
    if (!el || el.nodeType !== 1) return true;
    const tag = el.tagName.toLowerCase();
    if (tag === "script" || tag === "style" || tag === "noscript" || tag === "template") {
      return true;
    }
    if ((el.getAttribute("type") || "").toLowerCase() === "hidden") return true;
    if (el.getAttribute("aria-hidden") === "true" || el.hidden) return true;
    try {
      const style = window.getComputedStyle(el);
      if (style.display === "none" || style.visibility === "hidden") return true;
    } catch (e) {
      return true;
    }
    return false;
  }

  function sensitive(el) {
    const tag = el.tagName.toLowerCase();
    if (tag !== "input" && tag !== "textarea") return false;
    const kind = (el.getAttribute("type") || "").toLowerCase();
    if (kind === "password" || kind === "file" || kind === "hidden") return true;
    const hint = [
      el.getAttribute("name") || "",
      el.getAttribute("id") || "",
      el.getAttribute("autocomplete") || "",
      named(el),
    ]
      .join(" ")
      .toLowerCase();
    return /password|passwd|secret|token|otp|cvv|cvc|card|ssn|one-time|cc-|密码|口令|验证码|银行卡/.test(hint);
  }

  function named(el) {
    const aria = (el.getAttribute("aria-label") || "").trim();
    if (aria) return clip(aria, 120);
    const labelled = el.getAttribute("aria-labelledby");
    if (labelled) {
      const text = labelled
        .split(/\s+/)
        .map(function (id) {
          const node = document.getElementById(id);
          return node ? node.innerText || node.textContent || "" : "";
        })
        .join(" ")
        .trim();
      if (text) return clip(text, 120);
    }
    if (el.id && window.CSS && CSS.escape) {
      const lab = document.querySelector('label[for="' + CSS.escape(el.id) + '"]');
      if (lab && (lab.innerText || "").trim()) return clip(lab.innerText, 120);
    }
    const wrap = el.closest ? el.closest("label") : null;
    if (wrap && (wrap.innerText || "").trim()) return clip(wrap.innerText, 120);
    const placeholder = (el.getAttribute("placeholder") || "").trim();
    if (placeholder) return clip(placeholder, 120);
    if (el.tagName.toLowerCase() === "option") return clip(el.textContent || "", 120);
    return clip(el.innerText || el.getAttribute("title") || el.getAttribute("alt") || "", 120);
  }

  function interesting(el, role) {
    if (!role) return false;
    if (role === "heading" || role === "row" || role === "alert" || role === "status") return true;
    return (
      role === "link" ||
      role === "button" ||
      role === "textbox" ||
      role === "checkbox" ||
      role === "radio" ||
      role === "combobox" ||
      role === "option"
    );
  }

  function walk() {
    const out = [];
    const root = document.body || document.documentElement;
    if (!root) return out;
    const stack = [root];
    let seen = 0;
    while (stack.length && seen < 2000) {
      const el = stack.pop();
      seen += 1;
      if (!el || el.nodeType !== 1) continue;
      if (hidden(el)) continue;
      if (el.shadowRoot) {
        /* Closed and open shadow trees stay manual in the first version. */
      } else {
        const kids = el.children;
        for (let i = kids.length - 1; i >= 0; i -= 1) stack.push(kids[i]);
      }
      if (el.tagName === "IFRAME" || el.tagName === "CANVAS") continue;
      const role = roleOf(el);
      if (!interesting(el, role)) continue;
      const name = named(el);
      if (!name && role !== "textbox") continue;
      const tag = el.tagName.toLowerCase();
      const kind = (el.getAttribute("type") || "").toLowerCase();
      out.push({
        node: el,
        tag: tag,
        role: role,
        name: name,
        type: kind,
        disabled: !!(el.disabled || el.matches(":disabled") || el.getAttribute("aria-disabled") === "true"),
        checked: !!(el.checked || el.getAttribute("aria-checked") === "true"),
        required: !!(el.required || el.getAttribute("aria-required") === "true"),
        sensitive: sensitive(el),
        inForm: !!el.form || !!el.closest("form"),
        commit: kind === "submit" || el.getAttribute("type") === "submit",
        optionIndex: tag === "option" && el.parentElement ? el.index : null,
      });
    }
    out.incomplete = stack.length > 0;
    return out;
  }

  function identityCount(items, item) {
    let count = 0;
    for (let i = 0; i < items.length; i += 1) {
      const other = items[i];
      if (other.tag === item.tag && other.role === item.role && other.name === item.name) {
        count += 1;
      }
    }
    return count;
  }

  function nthOf(items, item) {
    let nth = 0;
    for (let i = 0; i < items.length; i += 1) {
      const other = items[i];
      if (other === item) return nth;
      if (other.tag === item.tag && other.role === item.role && other.name === item.name) nth += 1;
    }
    return 0;
  }

  function grokObserve(args) {
    const offset = Math.max(0, Number(args && args.offset) || 0);
    const limit = Math.min(80, Math.max(1, Number(args && args.limit) || 80));
    if (!sameOrigin(args.origin)) return { code: "DOCUMENT_CHANGED" };
    const state = registry();
    const found = walk();
    const page = found.slice(offset, offset + limit).map(function (item) {
      return {
        nodeId: identity(item.node),
        tag: item.tag,
        role: item.role,
        name: item.name,
        type: item.type,
        disabled: item.disabled,
        checked: item.checked,
        required: item.required,
        sensitive: item.sensitive,
        inForm: item.inForm,
        commit: item.commit,
        nth: nthOf(found, item),
        matchCount: identityCount(found, item),
        optionIndex: item.optionIndex,
      };
    });
    const text = clip((document.body && document.body.innerText) || "", 4000);
    return {
      title: clip(document.title || "", 180),
      path: location.pathname || "/",
      ready: document.readyState || "",
      doc: state.doc,
      incomplete: found.incomplete,
      text: text,
      elements: page,
      truncated: found.length > offset + page.length,
      total: found.length,
    };
  }

  function matches(item, args) {
    return item.tag === args.tag && item.role === args.role && item.name === args.name;
  }

  function grokFind(args) {
    if (registry().doc !== args.doc) return { code: "DOCUMENT_CHANGED" };
    const found = walk().filter(function (item) {
      return matches(item, args);
    });
    if (found.length !== Number(args.matchCount)) return { code: "STALE_REF" };
    const item = found[Number(args.nth)];
    if (!item || !item.node || !item.node.isConnected || identity(item.node) !== args.nodeId) return { code: "STALE_REF" };
    if ((location.pathname || "/") !== args.path) return { code: "DOCUMENT_CHANGED" };
    return { item: item };
  }

  function userBusy(target) {
    const active = document.activeElement;
    if (!active || active === document.body || active === document.documentElement) return false;
    if (target && (active === target || (target.contains && target.contains(active)))) return false;
    const tag = (active.tagName || "").toLowerCase();
    return tag === "input" || tag === "textarea" || tag === "select" || !!active.isContentEditable;
  }

  // Test the current layout first. Centering a visible sidebar link scrolls
  // its ancestors and can move it behind a sticky header.
  function hitOk(node) {
    const rects = node.getClientRects();
    for (let i = 0; i < rects.length; i += 1) {
      const rect = rects[i];
      const left = Math.max(0, rect.left);
      const top = Math.max(0, rect.top);
      const right = Math.min(window.innerWidth, rect.left + rect.width);
      const bottom = Math.min(window.innerHeight, rect.top + rect.height);
      if (right - left < 1 || bottom - top < 1) continue;
      const hit = document.elementFromPoint((left + right) / 2, (top + bottom) / 2);
      if (hit && (hit === node || node.contains(hit))) return true;
    }
    return false;
  }

  function writeValue(node, text) {
    const proto =
      node instanceof HTMLTextAreaElement
        ? HTMLTextAreaElement.prototype
        : HTMLInputElement.prototype;
    const desc = Object.getOwnPropertyDescriptor(proto, "value");
    if (desc && desc.set) desc.set.call(node, text);
    else node.value = text;
    node.dispatchEvent(new Event("input", { bubbles: true }));
    node.dispatchEvent(new Event("change", { bubbles: true }));
    return String(node.value) === text;
  }

  function grokAct(args) {
    try {
      if (!args || !sameOrigin(args.origin)) return { ok: false, code: "DOCUMENT_CHANGED" };
      if (args.op === "scroll") {
        if (userBusy(null)) return { ok: false, code: "PAUSED" };
        const screens = Math.min(3, Math.max(1, Number(args.screens) || 1));
        const dir = args.direction === "up" ? -1 : 1;
        const before = window.scrollY || 0;
        const height = window.innerHeight || 800;
        window.scrollBy(0, dir * height * screens);
        const after = window.scrollY || 0;
        const max = Math.max(0, (document.documentElement.scrollHeight || 0) - height);
        const atBoundary = dir < 0 ? after <= 1 : after >= max - 2;
        return { ok: true, changed: after !== before, atBoundary: atBoundary, scrollY: Math.round(after) };
      }
      const found = grokFind(args);
      if (found.code) return { ok: false, code: found.code };
      const node = found.item.node;
      if (userBusy(node)) return { ok: false, code: "PAUSED" };
      if (found.item.disabled) return { ok: false, code: "NOT_INTERACTABLE" };
      if (found.item.sensitive) return { ok: false, code: "ACTION_DENIED" };
      if (!hitOk(node)) {
        try {
          node.scrollIntoView({ block: "nearest", inline: "nearest", behavior: "instant" });
        } catch (e) {
          return { ok: false, code: "NOT_INTERACTABLE" };
        }
        // Scrolling may replace virtualized rows or change the document.
        // Never transfer an approval to a different node, even with the same name.
        if (!sameOrigin(args.origin)) return { ok: false, code: "DOCUMENT_CHANGED" };
        const current = grokFind(args);
        if (current.code) return { ok: false, code: current.code };
        if (current.item.node !== node) return { ok: false, code: "STALE_REF" };
        if (userBusy(node)) return { ok: false, code: "PAUSED" };
        if (current.item.sensitive) return { ok: false, code: "ACTION_DENIED" };
        if (current.item.disabled || !hitOk(node)) return { ok: false, code: "NOT_INTERACTABLE" };
      }
      if (args.op === "press") {
        // DOM events only. Never send an OS key to whichever window has focus.
        if (!(node instanceof HTMLInputElement) || node.readOnly ||
            !/^(text|search|email|tel|url|number)$/.test(node.type) ||
            typeof args.expectedText !== "string" || !args.expectedText.trim() ||
            /[\u0000-\u001f\u007f-\u009f\u2028-\u202e\u2066-\u2069]/u.test(args.expectedText)) {
          return { ok: false, code: "ACTION_DENIED" };
        }
        if (node.value !== args.expectedText) return { ok: false, code: "STALE_REF" };
        node.focus({ preventScroll: true });
        // Focus handlers may replace the field, change its text, or navigate.
        const valid = () => {
          if (!node.isConnected || node !== document.activeElement ||
              !sameOrigin(args.origin) || node.value !== args.expectedText || node.readOnly) return false;
          const live = grokFind(args);
          return !live.code && live.item.node === node && !live.item.sensitive &&
            !live.item.disabled && hitOk(node);
        };
        if (!valid()) return { ok: false, code: "STALE_REF" };
        const key = (type) => node.dispatchEvent(new KeyboardEvent(type, {
          key: "Enter", code: "Enter", keyCode: 13, which: 13,
          charCode: type === "keypress" ? 13 : 0,
          bubbles: true, cancelable: true, composed: true, view: window,
        }));
        try {
          // Do not invoke submit(), click(), or repeat the key if the page
          // consumes it or clears the value during the event sequence.
          if (key("keydown") && valid()) key("keypress");
          if (valid()) key("keyup");
          return { ok: true, dispatched: true };
        } catch (_) {
          return { ok: false, code: "OUTCOME_UNKNOWN" };
        }
      }
      if (args.op === "fill") {
        if (node.readOnly || !(node instanceof HTMLTextAreaElement ||
            (node instanceof HTMLInputElement && /^(text|email|tel|url|search|number)$/.test(node.type)))) {
          return { ok: false, code: "NOT_INTERACTABLE" };
        }
        const accepted = writeValue(node, String(args.text == null ? "" : args.text));
        return { ok: accepted, accepted: accepted, code: accepted ? null : "NOT_INTERACTABLE" };
      }
      if (args.op === "click") {
        node.click();
        return { ok: true, dispatched: true, trusted: false };
      }
      if (args.op === "select") {
        if (!(node instanceof HTMLSelectElement)) return { ok: false, code: "UNSUPPORTED" };
        const index = Number(args.optionIndex);
        const option = node.options[index];
        if (!option || identity(option) !== args.optionId || named(option) !== args.optionName) {
          return { code: "STALE_REF" };
        }
        if (option.matches(":disabled")) return { code: "NOT_INTERACTABLE" };
        node.selectedIndex = index;
        node.dispatchEvent(new Event("input", { bubbles: true }));
        node.dispatchEvent(new Event("change", { bubbles: true }));
        const accepted = node.selectedIndex === index;
        return { ok: accepted, accepted: accepted, code: accepted ? null : "NOT_INTERACTABLE" };
      }
      return { ok: false, code: "UNSUPPORTED" };
    } catch (e) {
      return { ok: false, code: "UNSUPPORTED" };
    }
  }

  return JSON.stringify(/*__GROK_CALL__*/);
})()
