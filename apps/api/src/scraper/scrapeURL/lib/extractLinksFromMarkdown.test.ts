import { extractLinksFromMarkdown } from "./extractLinksFromMarkdown";

const BASE = "https://example.com/llms.txt";

describe("extractLinksFromMarkdown", () => {
  it("keeps a trailing period that belongs to an inline-link destination", () => {
    expect(
      extractLinksFromMarkdown("[docs](https://example.com/v1.)", BASE),
    ).toEqual(["https://example.com/v1."]);
  });

  it("does not extract a URL that only appears in an inline-link title", () => {
    expect(
      extractLinksFromMarkdown(
        '[docs](https://example.com/guide "See https://other.example.com")',
        BASE,
      ),
    ).toEqual(["https://example.com/guide"]);
  });

  it("does not re-match autolinks or reference destinations as bare URLs", () => {
    expect(
      extractLinksFromMarkdown(
        "<https://example.com/a?>\n[ref]: https://example.com/foo.",
        BASE,
      ).sort(),
    ).toEqual(["https://example.com/a?", "https://example.com/foo."].sort());
  });

  it("still strips sentence punctuation from a truly bare URL", () => {
    expect(
      extractLinksFromMarkdown("See https://example.com/path.", BASE),
    ).toEqual(["https://example.com/path"]);
  });

  it("still finds a bare URL that appears beside a delimited link", () => {
    expect(
      extractLinksFromMarkdown(
        "[docs](https://example.com/a) and https://example.com/b",
        BASE,
      ).sort(),
    ).toEqual(["https://example.com/a", "https://example.com/b"].sort());
  });

  it("does not extract URLs from images or fenced code", () => {
    const text = [
      "![logo](https://example.com/logo.png)",
      "",
      "```",
      "https://example.com/in-code",
      "```",
      "",
      "See [guide](https://example.com/guide).",
    ].join("\n");
    expect(extractLinksFromMarkdown(text, BASE)).toEqual([
      "https://example.com/guide",
    ]);
  });
});
