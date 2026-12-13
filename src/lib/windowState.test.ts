import { describe, expect, it } from "vitest";
import { snapshot, stateText, windowState, type PageElement } from "./windowState";

/** A page fixture: a small element tree (no DOM is needed; `shown` is given by the test). */
interface Fix extends PageElement {
  attrs: Record<string, string>;
  hide?: boolean;
}

function el(tag: string, attrs: Record<string, string> = {}, kids: (Fix | string)[] = [], cls = ""): Fix {
  const children = kids.filter((k): k is Fix => typeof k !== "string");
  const own = kids.filter((k): k is string => typeof k === "string").join("");
  const node: Fix = {
    tagName: tag.toUpperCase(),
    className: cls,
    attrs,
    children,
    textContent: own + children.map((c) => c.textContent ?? "").join(" "),
    getAttribute: (k) => attrs[k] ?? null,
  };
  return node;
}

const shown = (e: PageElement) => !(e as Fix).hide;

function runPage() {
  const answer = el("button", {}, ["Answer it"]);
  const confirm = el("button", {}, ["Confirm"]);
  const leave = el("button", { disabled: "" }, ["Leave the plan as it is"]);
  const hidden = el("button", {}, ["Never shown"]);
  hidden.hide = true;
  const card = el(
    "div",
    {},
    [
      el("strong", {}, ["This run"]),
      answer,
      hidden,
      el(
        "ol",
        {},
        [el("li", {}, ["step 1 done"]), el("li", {}, ["step 2 started"]), el("li", {}, ["asked a question"])],
        "timeline",
      ),
    ],
    "run-screen",
  );
  const change = el("div", { "aria-label": "Change to the plan" }, [confirm, leave], "question");
  const tabs = el("div", {}, [
    el("button", { role: "tab", "aria-selected": "true" }, ["Plan"]),
    el("button", { role: "tab" }, ["Chat"]),
  ]);
  return el("div", {}, [tabs, card, change]);
}

describe("window state text (step 78)", () => {
  it("lists a run card and an open change card with their buttons and the last timeline lines", () => {
    const text = windowState(runPage(), { project: "jagnar", view: "plan" }, shown);
    expect(text).toContain('Jagnar window: project "jagnar", view: plan.');
    expect(text).toContain("This run: buttons Answer it.");
    expect(text).toContain("Last lines: step 1 done | step 2 started | asked a question");
    expect(text).toContain("Change to the plan: buttons Confirm, Leave the plan as it is [disabled].");
    expect(text).toContain("Elsewhere in the window: buttons Plan [selected], Chat.");
    expect(text).not.toContain("Never shown");
    expect(text).toContain("No dialog is open.");
  });

  it("names an open dialog with its buttons, and the settings page when it is open", () => {
    const dialog = el("div", { role: "dialog", "aria-label": "Quit Jagnar" }, [
      el("button", {}, ["Keep running"]),
      el("button", {}, ["Quit"]),
    ]);
    const text = windowState(el("div", {}, [dialog]), { settings: "voice" }, shown);
    expect(text).toContain("no project open, settings page open (voice).");
    expect(text).toContain('Dialog "Quit Jagnar": buttons Keep running, Quit.');
    expect(text).not.toContain("No dialog is open.");
  });

  it("says nothing is shown for a hidden page, and keeps long lists short", () => {
    const gone = el("div");
    gone.hide = true;
    expect(windowState(gone, {}, shown)).toBe("Jagnar window: nothing is shown.");
    const many = el(
      "div",
      {},
      Array.from({ length: 30 }, (_, i) => el("button", {}, [`Button ${i}`])),
      "card",
    );
    const snap = snapshot(el("div", {}, [many]), shown)!;
    expect(stateText(snap, {})).toContain("and 18 more");
  });
});

describe("the state never carries typed values or secrets", () => {
  it("leaves out inputs, textareas and secret fields inside a sign-in dialog, but keeps button names", () => {
    const dialog = el("div", { role: "dialog", "aria-label": "Sign in" }, [
      el("strong", {}, ["Sign in to the account"]),
      el("input", { type: "password", value: "hunter2" }, ["hunter2"]),
      el("textarea", {}, ["sk-live-SECRETKEY"]),
      el("div", { contenteditable: "true" }, ["typed-token-123"]),
      el("div", { id: "api-key-field" }, ["abcd-efgh-key"]),
      el("div", { role: "textbox" }, ["another typed value"]),
      el("button", {}, ["Sign in", el("textarea", {}, ["leaky-nested-value"])]),
      el("button", { class: "token-help" }, ["Get a token"]),
      el("li", {}, ["Line before", el("input", {}, ["inline-typed"])]),
    ]);
    const text = windowState(el("main", {}, [dialog]), {}, shown);
    for (const secret of [
      "hunter2",
      "SECRETKEY",
      "typed-token-123",
      "abcd-efgh-key",
      "another typed value",
      "leaky-nested-value",
      "inline-typed",
    ]) {
      expect(text).not.toContain(secret);
    }
    expect(text).toContain("Sign in");
    expect(text).toContain("Get a token");
  });
});
