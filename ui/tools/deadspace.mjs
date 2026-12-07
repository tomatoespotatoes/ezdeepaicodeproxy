/** Cards that are much taller than their content: the "empty bottom" smell. */
import puppeteer from "puppeteer";
const b = await puppeteer.launch({ headless: true, args: ["--no-sandbox", "--disable-gpu"] });
const p = await b.newPage();
await p.setViewport({ width: 1440, height: 900 });
await p.goto(process.argv[2] ?? "http://127.0.0.1:8788/", { waitUntil: "networkidle2" });
await p.waitForSelector(".app");
const tabs = await p.$$eval(".nav-item", (n) => n.map((x) => (x.textContent ?? "").trim()));
const out = {};
for (const tab of tabs) {
  await p.evaluate((t) => {
    [...document.querySelectorAll(".nav-item")].find((n) => (n.textContent ?? "").trim() === t)?.click();
  }, tab);
  await new Promise((r) => setTimeout(r, 650));
  out[tab] = await p.evaluate(() => {
    return [...document.querySelectorAll(".card")].map((card) => {
      const r = card.getBoundingClientRect();
      const kids = [...card.children];
      const last = kids.length ? kids[kids.length - 1].getBoundingClientRect() : r;
      const style = getComputedStyle(card);
      const pad = parseFloat(style.paddingBottom) || 0;
      return {
        title: (card.querySelector(".caps")?.textContent ?? card.textContent ?? "").trim().slice(0, 26),
        height: Math.round(r.height),
        voidPx: Math.round(r.bottom - last.bottom - pad),
      };
    }).filter((c) => c.voidPx > 40).slice(0, 8);
  });
}
await b.close();
console.log(JSON.stringify(out, null, 2));
