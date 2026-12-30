import assert from "node:assert/strict";
import test from "node:test";
import { answerOf, buildPrompt, checkNotes, cleanBody, pullNumbers } from "./changelog.mjs";

test("pull requests are found in merge and squash commits, once and oldest first", () => {
  const subjects = ["Merge pull request #12 from a/b", "fix: a thing (#11)", "chore(release): v1.0.0", "fix #9 by hand", "Merge pull request #12 from a/b"];
  assert.deepEqual(pullNumbers(subjects), [11, 12]);
});

test("a description loses its comments and its validation", () => {
  assert.equal(cleanBody("<!-- hidden\n -->**Summary**\r\n\r\nText\n\n**Validation**\n\n- cargo test"), "**Summary**\n\nText");
  assert.equal(cleanBody("## Summary\nText\n## Validation\n- x"), "## Summary\nText");
  assert.equal(cleanBody(null), "");
});

test("the prompt carries every pull request", () => {
  const prompt = buildPrompt([{ number: 1, title: "feat: one", body: "First" }, { number: 2, title: "fix: two", body: null }]);
  assert.match(prompt, /#1 feat: one\nFirst\n\n---\n\n#2 fix: two/);
});

test("only release notes are published", () => {
  assert.equal(checkNotes("```markdown\nIntro.\n\n## New\n- A\n```\n"), "Intro.\n\n## New\n- A\n");
  assert.throws(() => checkNotes("Sorry, I cannot help with that."), /did not answer/);
  assert.throws(() => checkNotes(""), /did not answer/);
});

test("the answer is the last message of Copilot", () => {
  const lines = [{ type: "assistant.message", data: { content: "a" } }, { type: "assistant.message", data: { content: "## New" } }, { type: "result" }];
  assert.equal(answerOf(lines.map((line) => JSON.stringify(line)).join("\n") + "\n"), "## New");
  assert.equal(answerOf(""), "");
});
