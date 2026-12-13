import { describe, expect, it } from "vitest";
import {
  afterChange,
  allowAll,
  askable,
  asked,
  laterItems,
  leftItems,
  isLeftToSteps,
  startScope,
  chatWho,
  choicesFor,
  emptyDraft,
  foundIn,
  heldLine,
  missing,
  isOwnerStep,
  modeOfOption,
  needsReading,
  optionsOf,
  picked,
  sections,
  signedLine,
  stepsWithoutCheck,
  toAnswers,
  toChatDraft,
  withChoice,
  withValue,
  type StartForm,
  type StartItem,
} from "./startForm";

function item(id: number, kind: StartItem["kind"], words: string, secrets: string[] = []): StartItem {
  return { id, kind, step: "2", steps: ["2"], words, why: "", source: "planner", body: {}, secrets, answer: "" };
}

function form(): StartForm {
  return {
    planId: 1,
    status: "proposed",
    signedAt: null,
    items: [
      item(1, "grant", "restart service php-fpm on basevm376"),
      item(2, "grant", "write path /var/www/site on basevm376"),
      item(3, "login", "a login for scratch.test admin", ["SHOP_ADMIN_USER", "SHOP_ADMIN_PASSWORD"]),
      item(4, "secret", "STRIPE_TEST_KEY: the payment test key", ["STRIPE_TEST_KEY"]),
      { ...item(5, "check", "step 3: Done when `npm test` passes with at least 4 tests"), step: "3", steps: ["3"] },
      item(6, "never", "rewrite repo origin: never during a run"),
    ],
    steps: [
      {
        number: "3",
        title: "Settings page",
        goal: "",
        requirements: [],
        design: "",
        checks: ["the page looks right"],
        allowed: [],
        runnable: false,
      },
      {
        number: "4",
        title: "Help text",
        goal: "",
        requirements: [],
        design: "",
        checks: ["eyes: plain"],
        allowed: [],
        runnable: false,
      },
      {
        number: "1",
        title: "Restart",
        goal: "",
        requirements: [],
        design: "",
        checks: ["`true`"],
        allowed: [],
        runnable: true,
      },
    ],
    chat: [],
    held: [],
  };
}

describe("the start form", () => {
  it("shows its parts in order and only the parts it has", () => {
    const f = form();
    expect(sections(f).map((s) => s.kind)).toEqual(["grant", "login", "secret", "check", "never"]);
    f.items = f.items.filter((i) => i.kind === "grant");
    expect(sections(f).map((s) => [s.kind, s.items.length])).toEqual([["grant", 2]]);
  });

  it("asks every item but a never item, with its own answers", () => {
    expect(
      form()
        .items.filter(askable)
        .map((i) => i.id),
    ).toEqual([1, 2, 3, 4, 5]);
    expect(choicesFor("grant").map(([c]) => c)).toEqual(["yes", "no"]);
    expect(choicesFor("secret").map(([c]) => c)).toEqual(["given", "skip"]);
    expect(choicesFor("never")).toEqual([]);
  });

  it("offers the value the project already holds first (step 65)", () => {
    expect(choicesFor("secret", "theme/config.php")).toEqual([
      ["found", "Use the one found in theme/config.php"],
      ["given", "Enter it now"],
      ["skip", "Do without it"],
    ]);
    expect(choicesFor("grant", "x.php").map(([c]) => c)).toEqual(["yes", "no"]);
    const sms = { ...item(9, "secret", "SMS_KEY", ["SMS_KEY"]), body: { found_in: "theme/config.php" } };
    expect(foundIn(sms)).toBe("theme/config.php");
    expect(foundIn(item(8, "secret", "MAIL_KEY", ["MAIL_KEY"]))).toBe("");
    const f = { ...form(), items: [sms] };
    expect(missing(f, withChoice(emptyDraft(), 9, "found"))).toEqual([]);
  });

  it("names what is left before it can be signed", () => {
    const f = form();
    let d = emptyDraft();
    expect(missing(f, d)).toHaveLength(5);
    d = allowAll(f, d);
    expect(d.choices).toEqual({ 1: "yes", 2: "yes", 5: "yes" });
    d = withChoice(d, 2, "no");
    d = withChoice(d, 3, "given");
    d = withValue(d, 3, "SHOP_ADMIN_USER", "tester");
    d = withChoice(d, 4, "skip");
    expect(missing(f, d)).toEqual(['"a login for scratch.test admin": enter SHOP_ADMIN_PASSWORD']);
    d = withValue(d, 3, "SHOP_ADMIN_PASSWORD", "pw");
    expect(missing(f, d)).toEqual([]);
    // "Allow all" never overrides an answer given.
    expect(allowAll(f, d).choices[2]).toBe("no");
    // An answer an item does not offer is no answer.
    expect(missing(f, withChoice(d, 1, "given"))).toEqual(['"restart service php-fpm on basevm376": choose an answer']);
  });

  it("sends a value only for a given secret and only the names it asks for", () => {
    const f = form();
    let d = allowAll(f, emptyDraft());
    d = withChoice(d, 3, "given");
    d = withValue(d, 3, "SHOP_ADMIN_USER", "tester");
    d = withValue(d, 3, "SHOP_ADMIN_PASSWORD", "pw");
    d = withValue(d, 3, "OTHER", "not asked");
    d = withChoice(d, 4, "given");
    d = withValue(d, 4, "STRIPE_TEST_KEY", "sk");
    d = withChoice(d, 4, "skip");
    expect(toAnswers(f, d)).toEqual([
      { id: 1, answer: "yes", values: {} },
      { id: 2, answer: "yes", values: {} },
      { id: 3, answer: "given", values: { SHOP_ADMIN_USER: "tester", SHOP_ADMIN_PASSWORD: "pw" } },
      { id: 4, answer: "skip", values: {} },
      { id: 5, answer: "yes", values: {} },
    ]);
    // Leaving "given" forgets what was typed.
    expect(d.values[4]).toBeUndefined();
  });

  it("lists steps with no check the runner runs and none proposed", () => {
    expect(stepsWithoutCheck(form()).map((s) => s.number)).toEqual(["4"]);
  });

  it("says what a signed form holds, never a secret's value", () => {
    const f = form();
    expect(signedLine(f)).toBe("");
    f.status = "signed";
    const answers: Record<number, string> = { 1: "yes", 2: "no", 3: "given", 4: "skip", 5: "yes" };
    f.items = f.items.map((i) => ({ ...i, answer: answers[i.id] ?? "" }));
    const line = signedLine(f);
    expect(line).toContain("nothing in it is asked again");
    expect(line).toContain("allowed: restart service php-fpm on basevm376");
    expect(line).toContain("not allowed: write path /var/www/site on basevm376");
    expect(line).toContain("given: SHOP_ADMIN_USER, SHOP_ADMIN_PASSWORD");
    expect(line).toContain("done without: STRIPE_TEST_KEY");
    expect(line).toContain("checks added: step 3");
  });
});

describe("the chat on the start form", () => {
  const withBody = (i: StartItem, body: Record<string, unknown>): StartItem => ({ ...i, body: { ...i.body, ...body } });

  it("shows who said what and the changes that wait for a yes", () => {
    const f = form();
    expect(heldLine(f)).toBe("");
    f.chat = [
      { who: "owner", words: "Is the deploy needed?" },
      { who: "agent", words: "Yes; shall I reword it?" },
    ];
    f.held = ['reword "write path /var/www/site on basevm376" to "deploy the theme"'];
    expect(f.chat.map(chatWho)).toEqual(["You", "Plan agent"]);
    expect(heldLine(f)).toBe(
      'Waiting for your yes in the chat: reword "write path /var/www/site on basevm376" to "deploy the theme".',
    );
  });

  it("reads the answer the chat picked only when the item offers it", () => {
    const f = form();
    expect(picked(f.items[0])).toBe("");
    expect(picked(withBody(f.items[0], { picked: "no" }))).toBe("no");
    expect(picked(withBody(f.items[0], { picked: "given" }))).toBe("");
    expect(picked(withBody(f.items[3], { picked: "found" }))).toBe("");
    expect(picked(withBody(f.items[3], { picked: "found", found_in: "keys.php" }))).toBe("found");
  });

  it("keeps the owner's answers through a change, forgets dropped items and shows a new pick", () => {
    const before = form();
    before.items = before.items.map((i) => withBody(i, { key: `k${i.id}` }));
    let draft = withChoice(emptyDraft(), 1, "yes");
    draft = withChoice(draft, 2, "yes");
    draft = withValue(withChoice(draft, 4, "given"), 4, "STRIPE_TEST_KEY", "v");
    draft = withChoice(draft, 5, "yes");

    const after = structuredClone(before);
    // Item 1 reworded (same key), item 2 picked "no" by the chat, item 5 dropped and its id back for a new secret.
    after.items[0] = { ...after.items[0], words: "restart php-fpm on the test site" };
    after.items[1] = withBody(after.items[1], { picked: "no" });
    after.items[4] = { ...item(5, "secret", "MAIL_KEY", ["MAIL_KEY"]), body: { key: "secret:MAIL_KEY" } };
    const d = afterChange(before, after, draft);
    expect(d.choices[1]).toBe("yes");
    expect(d.choices[2]).toBe("no");
    expect(d.choices[4]).toBe("given");
    expect(d.values[4]).toEqual({ STRIPE_TEST_KEY: "v" });
    expect(d.choices[5]).toBeUndefined();
    expect(missing(after, d)).toContain('"MAIL_KEY": choose an answer');

    // A form loaded fresh shows the chat's picks as chosen.
    expect(afterChange(null, after, emptyDraft()).choices).toEqual({ 2: "no" });
  });
});

describe("a plain owner choice (bank F4)", () => {
  const choice = (): StartItem => ({
    ...item(7, "choice", "Which currency sign do the totals print?"),
    body: { options: ["$", "৳", 5] },
  });
  const f = (): StartForm => ({ ...form(), items: [choice()] });

  it("offers an answer or leaving it to the steps, in its own section", () => {
    expect(choicesFor("choice").map(([c]) => c)).toEqual(["given", "skip"]);
    expect(sections(f()).map((s) => s.kind)).toEqual(["choice"]);
    expect(optionsOf(choice())).toEqual(["$", "৳"]);
  });

  it("needs a typed answer, sends it as the answer text and never as a secret", () => {
    let d = withChoice(emptyDraft(), 7, "given");
    expect(missing(f(), d)).toEqual(['"Which currency sign do the totals print?": enter answer']);
    d = withValue(d, 7, "answer", "   ");
    expect(missing(f(), d)).toHaveLength(1);
    d = withValue(d, 7, "answer", "৳");
    expect(missing(f(), d)).toEqual([]);
    expect(toAnswers(f(), d)).toEqual([{ id: 7, answer: "given", values: { answer: "৳" } }]);
    expect(missing(f(), withChoice(emptyDraft(), 7, "skip"))).toEqual([]);
  });

  it("tells the chat the unsigned choice words but never a secret's value", () => {
    const secret: StartItem = { ...choice(), id: 8, kind: "secret", secrets: ["TOKEN"], words: "A token" };
    const form = { ...f(), items: [...f().items, secret] };
    let d = withValue(withChoice(emptyDraft(), 7, "given"), 7, "answer", "Tk");
    d = withValue(withChoice(d, 8, "given"), 8, "TOKEN", "s3cret-value");
    const sent = toChatDraft(form, d);
    expect(sent).toEqual([
      { id: 7, answer: "given", values: { answer: "Tk" } },
      { id: 8, answer: "given", values: {} },
    ]);
    expect(JSON.stringify(sent)).not.toContain("s3cret-value");
  });

  it("says the answer in the signed line, not as a given secret", () => {
    const signed: StartForm = {
      ...f(),
      status: "signed",
      items: [{ ...choice(), answer: "given", body: { answered: "৳" } }],
    };
    const line = signedLine(signed);
    expect(line).toContain("answered: Which currency sign do the totals print? ৳");
    expect(line).not.toContain("given:");
  });
});

describe("a run limited to some steps (F26)", () => {
  const limited = (): StartForm => {
    const f = form();
    // Items 1-4 belong to step 2, the check to step 3; item 7 only to step 12.
    const live = { ...item(7, "choice", "How should the live test run?"), step: "12", steps: ["12"] };
    return { ...f, items: [...f.items, live], later: [7] };
  };

  it("folds the items for later steps and asks the rest", () => {
    const f = limited();
    expect(laterItems(f).map((i) => i.id)).toEqual([7]);
    expect(asked(f).map((i) => i.id)).toEqual([1, 2, 3, 4, 5]);
    expect(sections(f).flatMap((s) => s.items.map((i) => i.id))).not.toContain(7);
    expect(toAnswers(f, withChoice(emptyDraft(), 7, "skip")).map((a) => a.id)).toEqual([]);
  });

  it("needs no answer for a later item to sign", () => {
    let d = emptyDraft();
    for (const id of [1, 2, 5]) d = withChoice(d, id, "yes");
    d = withChoice(withChoice(d, 3, "skip"), 4, "skip");
    expect(missing(limited(), d)).toEqual([]);
  });

  it("does not count a later item as skipped in the signed line", () => {
    const f = limited();
    const signed: StartForm = {
      ...f,
      status: "signed",
      signedAt: 1,
      items: f.items.map((i) => (i.id === 7 || i.kind === "never" ? i : { ...i, answer: "skip" })),
    };
    expect(signedLine(signed)).not.toContain("live test");
  });

  it("a reopened form shows only the items still unanswered, never the answered ones again", () => {
    const f = limited();
    const reopened: StartForm = {
      ...f,
      signedAt: 1,
      later: [],
      items: f.items.map((i) => (i.id === 7 || i.kind === "never" ? i : { ...i, answer: "yes" })),
    };
    expect(asked(reopened).map((i) => i.id)).toEqual([7]);
    expect(sections(reopened).flatMap((s) => s.items.map((i) => i.id))).toEqual([7]);
  });

  it("reads the window's start settings as the core does", () => {
    const open = [
      { line: 3, number: "1" },
      { line: 9, number: "4" },
    ];
    expect(startScope(" 1-2, 5 ", false, -1, open, "1")).toEqual({ ranges: "1-2, 5", onlyStep: null });
    expect(startScope("", true, 9, open, "4")).toEqual({ ranges: "", onlyStep: "4" });
    expect(startScope("", true, 9, open, undefined)).toEqual({ ranges: "", onlyStep: "" });
    expect(startScope("", false, 9, open, "4").ranges).toMatch(/^4-/);
    expect(startScope("", false, -1, open, "1")).toEqual({ ranges: "", onlyStep: null });
  });
});

describe("an owner step's choice", () => {
  const ownerItem = (): StartItem => ({
    ...item(9, "choice", "What should it do at step 12?"),
    body: {
      owner_step: true,
      options: ["Write LIVE-TEST.md and leave step 12 open", "I do it myself"],
      modes: ["leave_open", "skip"],
    },
  });

  it("knows which offered option means which way, whatever the language of its words", () => {
    const i = ownerItem();
    expect(isOwnerStep(i)).toBe(true);
    expect(isOwnerStep(item(1, "choice", "Which sign?"))).toBe(false);
    expect(modeOfOption(i, "  i do it MYSELF ")).toBe("skip");
    expect(modeOfOption(i, "Write LIVE-TEST.md and leave step 12 open")).toBe("leave_open");
    expect(modeOfOption(i, "ich mache es selbst")).toBeNull();
  });

  it("sends only his own words to the reader, never an offered option", () => {
    const f = { ...form(), items: [ownerItem()] };
    let d = withChoice(emptyDraft(), 9, "given");
    d = withValue(d, 9, "answer", "I do it myself");
    expect(needsReading(f, d)).toEqual([]);
    d = withValue(d, 9, "answer", "prepare it and I test tomorrow");
    expect(needsReading(f, d).map((x) => x.said)).toEqual(["prepare it and I test tomorrow"]);
  });
});

describe("choices left to the steps (F47)", () => {
  const left: StartItem = {
    ...item(20, "choice", "Which currency sign?"),
    body: { left_to_steps: true, default: "$" },
  };
  const real = item(21, "choice", "Which account sends the mail?");
  const f = (): StartForm => ({ ...form(), items: [left, real] });

  it("are never asked, never block, and are listed apart with their default", () => {
    expect(isLeftToSteps(left)).toBe(true);
    expect(isLeftToSteps({ ...left, body: { left_to_steps: true } })).toBe(false);
    expect(asked(f()).map((i) => i.id)).toEqual([21]);
    expect(leftItems(f()).map((i) => i.id)).toEqual([20]);
    expect(sections(f()).flatMap((s) => s.items.map((i) => i.id))).toEqual([21]);
    expect(missing(f(), emptyDraft())).toEqual(['"Which account sends the mail?": choose an answer']);
  });

  it("send an answer only when the owner gives his own", () => {
    const skipped = withChoice(emptyDraft(), 20, "skip");
    expect(toAnswers(f(), skipped)).toEqual([]);
    const given = withValue(withChoice(emptyDraft(), 20, "given"), 20, "answer", "৳");
    expect(toAnswers(f(), given).map((a) => a.id)).toEqual([20]);
    expect(missing(f(), withChoice(emptyDraft(), 20, "given"))).toContain('"Which currency sign?": enter answer');
  });

  it("show in the signed line", () => {
    const signed: StartForm = { ...f(), status: "signed", signedAt: 1, items: [{ ...left, answer: "left" }] };
    expect(signedLine(signed)).toContain("left to the steps: Which currency sign? ($)");
  });
});
