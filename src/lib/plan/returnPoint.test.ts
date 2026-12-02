import { describe, expect, it } from "vitest";
import { copyLine, copyQuestion, pointLine, rewindQuestion, type ReturnPointInfo } from "./returnPoint";

const now = Math.floor(Date.now() / 1000);
const point = (p: Partial<ReturnPointInfo>): ReturnPointInfo => ({
  at: now,
  files: true,
  db: "",
  dbNote: "",
  rewoundAt: null,
  ...p,
});

describe("return point words", () => {
  it("baseline: the line names the files and the database the point holds", () => {
    expect(pointLine(point({ db: "shop" }))).toMatch(
      /^Saved before this run \(.+\): the files and the database shop\.$/,
    );
    expect(pointLine(point({}))).toMatch(/: the files\.$/);
  });

  it("says plainly when the database could not be saved", () => {
    expect(pointLine(point({ dbNote: "no mysqldump was found" }))).toContain(
      "Not the database: no mysqldump was found.",
    );
  });

  it("shows nothing when the files are gone, and the rewind once it happened", () => {
    expect(pointLine(null)).toBe("");
    expect(pointLine(point({ files: false }))).toBe("");
    expect(pointLine(point({ rewoundAt: now }))).toMatch(
      /^Rewound at .+: the files are as they were before this run\.$/,
    );
  });

  it("baseline: files changed after the run are named in one short question", () => {
    expect(rewindQuestion(["a.txt"])).toBe(
      "A file was changed after this run (a.txt). Rewinding puts it back too. Rewind anyway?",
    );
    const many = ["1", "2", "3", "4", "5", "6", "7"];
    expect(rewindQuestion(many)).toBe(
      "7 files were changed after this run (1, 2, 3, 4, 5 and 2 more). Rewinding puts them back too. Rewind anyway?",
    );
  });
});

describe("copy-first words", () => {
  it("baseline: the question is one plain offer with the copy's size", () => {
    expect(copyQuestion({ files: 12727, bytes: 4.9 * 1024 ** 3 })).toBe(
      "Work on a copy first? The steps change a copy of the project (12,727 files, 4.9 GB), and the work reaches the project only when every step is done. Without it the steps change the project itself, and you can rewind it after the run.",
    );
    expect(copyQuestion({ files: 3, bytes: 10 })).toContain("(3 files, 1 MB)");
    expect(copyQuestion(null)).toContain("a copy of the project, and");
  });

  it("the line under the run says where the work is", () => {
    expect(copyLine(null)).toBe("");
    expect(copyLine({ copy: "E:/www/site-jagnar-copy", status: "working", said: "x" })).toBe(
      "The steps work on a copy at E:/www/site-jagnar-copy.",
    );
    expect(copyLine({ copy: "c", status: "kept", said: "Not every step is done." })).toBe("Not every step is done.");
  });
});
