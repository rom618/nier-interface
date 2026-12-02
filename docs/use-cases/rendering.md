# Reply rendering

As rom, I want replies drawn like in a good terminal or docs page, so that code, links and diagrams
read well.

- UC-render-1 (e2e, live) A reply with a rust block shows colored code with a copy button; a mermaid
  diagram renders; a math span renders; an svg fence is an image, never markup.
- UC-render-2 (e2e) A topic path in a reply opens the file viewer.
- UC-render-3 (e2e) `owner/repo#12` links to the GitHub issue.
- UC-render-4 (e2e) `:heart:` renders as an emoji.
- Failure: unknown code language shows plain; a diagram that fails to parse shows its source; the
  main bundle grows by under 60 KB gzipped (diagram and math load only when used).
- How it works: code fences are colored by highlight.js (about 20 languages, unknown ones stay
  plain); `out/x.md`, `in/`, `work/`, `pending/`, `scratch-out/` paths (also in backticks, or absolute
  inside the topic folder) open the Files viewer; `$$..$$`, `\[..\]` and `\(..\)` are math
  (katex), a mermaid fence is a diagram, both loaded on first use; an svg fence is shown as an
  image; `:name:` shortcodes (about 190) turn into emoji in replies and while typing in the box.
