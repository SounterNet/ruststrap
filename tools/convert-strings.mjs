// Converts Corestrap's .resx translations to the JSON files in assets/lang.
// Usage: node tools/convert-strings.mjs <path to Bloxstrap/Resources>
import fs from "node:fs";
import path from "node:path";

const source = process.argv[2];
const locales = ["en-US", "ar", "bg", "cs", "de", "da", "es-ES", "fa", "fi", "fil", "fr", "hi", "hr",
  "id", "it", "ja", "ko", "lv", "lt", "nl", "pl", "pt-BR", "ro", "ru", "sv-SE", "th", "tr", "vi",
  "zh-Hans-CN", "zh-Hant-HK", "zh-Hant-TW"];

// these credit the people who made Corestrap, so the name has to stay
const keepName = new Set(["About.Translators.Description", "Menu.About.Contributors.Description"]);

const decode = (text) => text
  .replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&apos;/g, "'")
  .replace(/&#x([0-9a-f]+);/gi, (_, n) => String.fromCodePoint(parseInt(n, 16)))
  .replace(/&#(\d+);/g, (_, n) => String.fromCodePoint(Number(n)))
  .replace(/&amp;/g, "&");

function read(file) {
  const xml = fs.readFileSync(path.join(source, file), "utf8").replace(/<!--[\s\S]*?-->/g, "");
  const strings = {};
  for (const [, key, value] of xml.matchAll(/<data name="([^"]+)"[^>]*>\s*<value>([\s\S]*?)<\/value>/g)) {
    let text = decode(value).replace(/\r\n/g, "\n").trim();
    if (!keepName.has(key)) text = text.replace(/Corestrap|Bloxstrap/g, "Ruststrap");
    strings[key] = text;
  }
  return strings;
}

fs.mkdirSync("assets/lang", { recursive: true });
const english = read("Strings.resx");
fs.writeFileSync("assets/lang/en.json", JSON.stringify(english, null, 1) + "\n");
for (const locale of locales) {
  const strings = read(`Strings.${locale}.resx`);
  for (const key of Object.keys(strings))
    if (!(key in english) || strings[key] === "" || strings[key] === english[key]) delete strings[key];
  fs.writeFileSync(`assets/lang/${locale}.json`, JSON.stringify(strings, null, 1) + "\n");
}
