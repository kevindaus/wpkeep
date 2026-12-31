import { expect, test } from "vitest";

import { read, write } from "./lines";

test("a file keeps its line endings", () => {
  for (const text of ["", "one", "a\nb\n", "a\r\nb\r\n", "a\rb", "\u{feff}a\r\n"]) {
    const { shown, ending, isMixed } = read(text);
    expect(shown).not.toContain("\r");
    expect(isMixed).toBe(false);
    expect(write(shown, ending)).toBe(text);
  }
  const mixed = read("a\r\nb\r\nc\n");
  expect(mixed).toEqual({ shown: "a\nb\nc\n", ending: "\r\n", isMixed: true });
});
