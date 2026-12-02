import hljs from "highlight.js/lib/core";
import bash from "highlight.js/lib/languages/bash";
import c from "highlight.js/lib/languages/c";
import cpp from "highlight.js/lib/languages/cpp";
import css from "highlight.js/lib/languages/css";
import diff from "highlight.js/lib/languages/diff";
import go from "highlight.js/lib/languages/go";
import ini from "highlight.js/lib/languages/ini";
import java from "highlight.js/lib/languages/java";
import javascript from "highlight.js/lib/languages/javascript";
import json from "highlight.js/lib/languages/json";
import markdown from "highlight.js/lib/languages/markdown";
import nix from "highlight.js/lib/languages/nix";
import python from "highlight.js/lib/languages/python";
import rust from "highlight.js/lib/languages/rust";
import shell from "highlight.js/lib/languages/shell";
import sql from "highlight.js/lib/languages/sql";
import typescript from "highlight.js/lib/languages/typescript";
import xml from "highlight.js/lib/languages/xml";
import yaml from "highlight.js/lib/languages/yaml";
import { useState } from "react";

const LANGS = { bash, c, cpp, css, diff, go, ini, java, javascript, json, markdown, nix, python, rust, shell, sql, typescript, xml, yaml };
for (const [name, def] of Object.entries(LANGS)) hljs.registerLanguage(name, def);
hljs.registerAliases(["tsx", "ts"], { languageName: "typescript" });
hljs.registerAliases(["jsx", "js"], { languageName: "javascript" });
hljs.registerAliases(["sh", "zsh", "fish", "console"], { languageName: "bash" });
hljs.registerAliases(["rs"], { languageName: "rust" });
hljs.registerAliases(["py"], { languageName: "python" });
hljs.registerAliases(["yml"], { languageName: "yaml" });
hljs.registerAliases(["patch"], { languageName: "diff" });
hljs.registerAliases(["md"], { languageName: "markdown" });

export function highlight(code: string, lang: string | undefined): string | null {
  const l = (lang ?? "").trim().split(/\s+/)[0].toLowerCase();
  if (!l || !hljs.getLanguage(l)) return null;
  return hljs.highlight(code, { language: l, ignoreIllegals: true }).value;
}

export function CodeBlock({ code, lang }: { code: string; lang?: string }) {
  const [copied, setCopied] = useState(false);
  const html = highlight(code, lang);
  const copy = () => {
    void navigator.clipboard
      ?.writeText(code)
      .then(() => {
        setCopied(true);
        setTimeout(() => setCopied(false), 1500);
      })
      .catch(() => undefined);
  };
  return (
    <div className="code">
      <button type="button" className="codecopy" data-act="copy-code" aria-label="Copy code" onClick={copy}>
        {copied ? "Copied" : "Copy"}
      </button>
      {html === null ? <pre>{code}</pre> : <pre className="hl" data-lang={lang} dangerouslySetInnerHTML={{ __html: html }} />}
    </div>
  );
}
