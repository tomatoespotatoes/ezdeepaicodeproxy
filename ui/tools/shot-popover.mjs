import puppeteer from "puppeteer";
const b = await puppeteer.launch({ headless: true, args: ["--no-sandbox", "--disable-gpu"] });
const p = await b.newPage();
await p.setViewport({ width: 1440, height: 900 });
await p.goto("http://127.0.0.1:8788/", { waitUntil: "networkidle2" });
await p.waitForSelector(".app");
await p.evaluate(() => {
  [...document.querySelectorAll(".btn")].find((n) => (n.textContent ?? "").includes("Appearance"))?.click();
});
await new Promise((r) => setTimeout(r, 500));
const box = await p.evaluate(() => {
  const pop = document.querySelector(".pop");
  if (!pop) return null;
  const r = pop.getBoundingClientRect();
  return { x: Math.max(0, r.x - 12), y: Math.max(0, r.y - 12), width: r.width + 24, height: Math.min(r.height + 24, 900 - Math.max(0, r.y - 12)) };
});
await p.screenshot({ path: "shots/unslop-appearance.png", clip: box ?? undefined });
await b.close();
console.log("popover box:", JSON.stringify(box));
