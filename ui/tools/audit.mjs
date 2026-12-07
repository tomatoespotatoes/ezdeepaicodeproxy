/**
 * Layout audit.
 *
 * Walks every tab and reports the two things that make a UI feel broken:
 * elements that overlap each other, and text that is clipped by its own box.
 * It prints geometry, not opinions, so a fix can be checked by re-running it.
 *
 *   node tools/audit.mjs <url>
 */

import puppeteer from "puppeteer";

const url = process.argv[2] ?? "http://127.0.0.1:8788/";
const browser = await puppeteer.launch({ headless: true, args: ["--no-sandbox", "--disable-gpu"] });
const page = await browser.newPage();
await page.setViewport({ width: 1440, height: 900, deviceScaleFactor: 1 });

const problems = [];
page.on("console", (m) => m.type() === "error" && problems.push(`console: ${m.text()}`));
page.on("pageerror", (e) => problems.push(`pageerror: ${e.message}`));

await page.goto(url, { waitUntil: "networkidle2" });
await page.waitForSelector(".app");

const tabs = await page.$$eval(".nav-item", (nodes) => nodes.map((n) => n.textContent?.trim() ?? ""));
const report = {};

for (const tab of tabs) {
  await page.evaluate((label) => {
    const button = [...document.querySelectorAll(".nav-item")].find(
      (n) => (n.textContent ?? "").trim() === label,
    );
    button?.click();
  }, tab);
  await new Promise((r) => setTimeout(r, 700));

  report[tab] = await page.evaluate(() => {
    const selectors = [".card", ".btn", ".field", ".pill", ".metric", "table.data tbody tr", ".empty", ".toast"];
    const nodes = [...document.querySelectorAll(selectors.join(","))];
    const items = nodes
      .map((node) => {
        const rect = node.getBoundingClientRect();
        return {
          tag: node.tagName.toLowerCase(),
          cls: node.className.toString().slice(0, 60),
          text: (node.textContent ?? "").trim().slice(0, 40),
          x: Math.round(rect.x),
          y: Math.round(rect.y),
          w: Math.round(rect.width),
          h: Math.round(rect.height),
        };
      })
      .filter((item) => item.w > 0 && item.h > 0);

    // Overlaps between elements that are not ancestor/descendant pairs.
    const overlaps = [];
    for (let i = 0; i < nodes.length; i += 1) {
      for (let j = i + 1; j < nodes.length; j += 1) {
        const a = nodes[i];
        const b = nodes[j];
        if (a.contains(b) || b.contains(a)) continue;
        const ra = a.getBoundingClientRect();
        const rb = b.getBoundingClientRect();
        const ox = Math.min(ra.right, rb.right) - Math.max(ra.left, rb.left);
        const oy = Math.min(ra.bottom, rb.bottom) - Math.max(ra.top, rb.top);
        if (ox > 2 && oy > 2) {
          overlaps.push({
            a: `${a.tagName.toLowerCase()}.${a.className.toString().slice(0, 30)} "${(a.textContent ?? "").trim().slice(0, 24)}"`,
            b: `${b.tagName.toLowerCase()}.${b.className.toString().slice(0, 30)} "${(b.textContent ?? "").trim().slice(0, 24)}"`,
            overlap: `${Math.round(ox)}x${Math.round(oy)}`,
          });
        }
      }
    }

    // Content wider or taller than the box that clips it.
    const clipped = [...document.querySelectorAll(".card *, .btn, .field, .pill, td, .caps, .label")]
      .filter((node) => {
        const rect = node.getBoundingClientRect();
        if (rect.width === 0) return false;
        const style = getComputedStyle(node);
        const clipsX = style.overflowX === "hidden" || style.overflow === "hidden";
        return (clipsX && node.scrollWidth > node.clientWidth + 1) || node.scrollHeight > node.clientHeight + 3;
      })
      .slice(0, 12)
      .map((node) => ({
        cls: `${node.tagName.toLowerCase()}.${node.className.toString().slice(0, 34)}`,
        text: (node.textContent ?? "").trim().slice(0, 40),
        scroll: `${node.scrollWidth}x${node.scrollHeight}`,
        client: `${node.clientWidth}x${node.clientHeight}`,
      }));

    // Elements pushed outside the page box.
    const pageBox = document.querySelector(".page")?.getBoundingClientRect();
    const outside = pageBox
      ? items.filter(
          (item) =>
            item.x + item.w > pageBox.right + 2 ||
            item.x < pageBox.left - 2 ||
            item.y + item.h > pageBox.bottom + 400,
        )
      : [];

    return { items: items.length, overlaps: overlaps.slice(0, 10), clipped, outside: outside.slice(0, 8) };
  });
}

await browser.close();
console.log(JSON.stringify({ problems, report }, null, 2));
