import { type Token, type Tokens, lexer } from "marked";

export type { Token, Tokens };

export function parseMarkdown(src: string): Token[] {
  return lexer(src.replace(/\r/g, ""), { gfm: true, breaks: true });
}

export function safeHref(href: string): string | null {
  const h = href.trim();
  return /^(https?:\/\/|mailto:|#|\/)/i.test(h) ? h : null;
}
