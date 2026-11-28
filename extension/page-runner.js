// Injected into the page via chrome.scripting.executeScript({ func: runInPage }).
// MUST stay self-contained: no imports, no references to module scope, because
// Chrome serializes this function's source and runs it in the page.
export async function runInPage(payload) {
  const WHOLE = /^\$\{\s*([^}]+?)\s*\}$/;
  const PARTIAL = /\$\{\s*([^}]+?)\s*\}/g;

  function pathOf(expression) {
    return expression.replace(/\[(\d+)\]/g, ".$1").split(".").filter(Boolean);
  }

  function lookup(vars, expression) {
    let current = vars;
    for (const key of pathOf(expression)) {
      if (current === null || current === undefined) return undefined;
      current = current[key];
    }
    return current;
  }

  function render(value, vars) {
    if (typeof value === "string") {
      const whole = value.match(WHOLE);
      if (whole) return lookup(vars, whole[1]);
      return value.replace(PARTIAL, (_, expression) => {
        const found = lookup(vars, expression);
        return found === null || found === undefined ? "" : String(found);
      });
    }
    if (Array.isArray(value)) return value.map((item) => render(item, vars));
    if (value && typeof value === "object") {
      const out = {};
      for (const key of Object.keys(value)) out[key] = render(value[key], vars);
      return out;
    }
    return value;
  }

  function requireElement(selector) {
    const element = document.querySelector(selector);
    if (!element) throw new Error(`no element matches ${selector}`);
    return element;
  }

  function read(element, attr) {
    if (attr) return element.getAttribute(attr);
    return (element.textContent || "").trim();
  }

  function fire(element, type) {
    element.dispatchEvent(new Event(type, { bubbles: true }));
  }

  function sleep(ms) {
    return new Promise((resolve) => setTimeout(resolve, ms));
  }

  const vars = Object.assign({}, payload && payload.args ? payload.args : {});

  async function runStep(step) {
    switch (step.op) {
      case "fill": {
        const element = requireElement(step.sel);
        element.focus();
        element.value = render(step.value, vars);
        fire(element, "input");
        fire(element, "change");
        return null;
      }
      case "click": {
        requireElement(step.sel).click();
        return null;
      }
      case "waitFor": {
        const timeout = step.timeoutMs === undefined ? 5000 : step.timeoutMs;
        const poll = step.pollMs === undefined ? 50 : step.pollMs;
        const deadline = Date.now() + timeout;
        for (;;) {
          const element = document.querySelector(step.sel);
          const matchesText = !step.text || (element && (element.textContent || "").includes(step.text));
          if (element && matchesText) return null;
          if (Date.now() >= deadline) {
            throw new Error(
              step.text
                ? `timeout waiting for ${step.sel} to contain ${JSON.stringify(step.text)}`
                : `timeout waiting for ${step.sel}`,
            );
          }
          await sleep(poll);
        }
      }
      case "extract": {
        vars[step.as] = read(requireElement(step.sel), step.attr);
        return null;
      }
      case "extractAll": {
        const all = Array.from(document.querySelectorAll(step.sel));
        const items = all.slice(0, step.limit).map((element) => read(element, step.attr));
        vars[step.as] = { items, total: all.length, truncated: all.length > step.limit };
        return null;
      }
      case "selectOption": {
        const element = requireElement(step.sel);
        element.value = render(step.value, vars);
        fire(element, "input");
        fire(element, "change");
        return null;
      }
      case "key": {
        const element = requireElement(step.sel);
        element.focus();
        for (const key of step.keys) {
          element.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
          element.dispatchEvent(new KeyboardEvent("keyup", { key, bubbles: true }));
        }
        return null;
      }
      case "assertText": {
        const text = (requireElement(step.sel).textContent || "").trim();
        if (!text.includes(step.contains)) {
          throw new Error(`expected ${JSON.stringify(step.contains)} in ${JSON.stringify(text)}`);
        }
        return null;
      }
      case "sleep": {
        await sleep(step.ms);
        return null;
      }
      case "fetchJson": {
        const response = await fetch(render(step.url, vars), { credentials: "include" });
        if (!response.ok) throw new Error(`HTTP ${response.status} for ${response.url}`);
        const data = await response.json();
        if (step.as) vars[step.as] = data;
        return null;
      }
      case "go": {
        const url = render(step.url, vars);
        // Navigation kills this execution context, so schedule it and finish first.
        setTimeout(() => {
          window.location.href = url;
        }, 0);
        return { navigated: url };
      }
      default:
        throw new Error(`unknown op: ${step.op}`);
    }
  }

  const steps = Array.isArray(payload && payload.steps) ? payload.steps : [];

  for (let index = 0; index < steps.length; index += 1) {
    const step = steps[index];
    try {
      const outcome = await runStep(step);
      if (outcome && outcome.navigated) return { ok: true, result: { navigated: outcome.navigated } };
    } catch (error) {
      return {
        ok: false,
        step: index,
        op: step.op,
        message: String((error && error.message) || error),
      };
    }
  }

  if (!payload || payload.result === undefined || payload.result === null) {
    return { ok: true, result: vars };
  }

  return { ok: true, result: render(payload.result, vars) };
}
