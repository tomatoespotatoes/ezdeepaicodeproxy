/**
 * Adjacency audit: finds sibling boxes that are visually stuck together.
 *
 * Two boxes are "stacked" when they share a horizontal band, "side by side"
 * when they share a vertical band. Anything with less than 6 px of clearance
 * along the free axis is reported, together with real overlaps.
 */
import puppeteer from "puppeteer";
const url = process.argv[2] ?? "http://127.0.0.1:8788/";
const browser = await puppeteer.launch({ headless: true, args: ["--no-sandbox", "--disable-gpu"] });
const page = await browser.newPage();
await page.setViewport({ width: 1440, height: 900 });
await page.goto(url, { waitUntil: "networkidle2" });
await page.waitForSelector(".app");
const tabs = await page.$$eval(".nav-item", (n) => n.map((x) => (x.textContent ?? "").trim()));
const out = {};
for (const tab of tabs) {
  await page.evaluate((label) => {
    [...document.querySelectorAll(".nav-item")].find((n) => (n.textContent ?? "").trim() === label)?.click();
  }, tab);
  await new Promise((r) => setTimeout(r, 600));
  out[tab] = await page.evaluate(() => {
    const parents = document.querySelectorAll(".card, .row, .row-between, .field-row, .stack, .stack-sm, .nav-fact, .seg, .topbar-right");
    const findings = [];
    for (const parent of parents) {
      const kids = [...parent.children].filter((k) => {
        const r = k.getBoundingClientRect();
        return r.width > 0 && r.height > 0;
      });
      for (let i = 1; i < kids.length; i += 1) {
        const a = kids[i - 1].getBoundingClientRect();
        const b = kids[i].getBoundingClientRect();
        const overlapX = Math.min(a.right, b.right) - Math.max(a.left, b.left);
        const overlapY = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
        let kind = "";
        let gap = 0;
        if (overlapX > 0 && overlapY > 0) {
          kind = "overlap";
          gap = -Math.min(overlapX, overlapY);
        } else if (overlapX > 0) {
          kind = "stacked";
          gap = -overlapY;
        } else if (overlapY > 0) {
          kind = "side";
          gap = -overlapX;
        } else {
          continue;
        }
        if (gap < 6) {
          findings.push({
            kind,
            gap: Math.round(gap * 10) / 10,
            parent: `${parent.tagName.toLowerCase()}.${parent.className.toString().slice(0, 26)}`,
            a: `${kids[i - 1].tagName.toLowerCase()}.${kids[i - 1].className.toString().slice(0, 22)} "${(kids[i - 1].textContent ?? "").trim().slice(0, 18)}"`,
            b: `${kids[i].tagName.toLowerCase()}.${kids[i].className.toString().slice(0, 22)} "${(kids[i].textContent ?? "").trim().slice(0, 18)}"`,
          });
        }
      }
    }
    return findings.slice(0, 20);
  });
}
await browser.close();
console.log(JSON.stringify(out, null, 2));
