// A text field knows only one kind of line ending. The file has to keep its own.

const ENDINGS = ["\r\n", "\n", "\r"] as const;
export type Ending = (typeof ENDINGS)[number];

/** The text as a field shows it, the ending that most lines have, and whether
 * some have another one. */
export function read(text: string): { shown: string; ending: Ending; isMixed: boolean } {
  const both = text.split("\r\n").length - 1;
  const counts: [Ending, number][] = [
    ["\r\n", both],
    ["\n", text.split("\n").length - 1 - both],
    ["\r", text.split("\r").length - 1 - both],
  ];
  const used = counts.filter(([, times]) => times > 0).sort(([, a], [, b]) => b - a);
  return {
    shown: text.replace(/\r\n?/g, "\n"),
    ending: used[0]?.[0] ?? "\n",
    isMixed: used.length > 1,
  };
}

export const write = (shown: string, ending: Ending) => shown.replaceAll("\n", ending);
