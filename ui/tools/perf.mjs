import puppeteer from "puppeteer";
const browser = await puppeteer.launch({ headless: true, args: ["--no-sandbox", "--disable-gpu"] });
const page = await browser.newPage();
await page.setViewport({ width: 1440, height: 900 });
const start = Date.now();
await page.goto(process.argv[2], { waitUntil: "networkidle2" });
await page.waitForSelector(".app");
const toFirstPaint = Date.now() - start;
const metrics = await page.evaluate(() => {
  const nav = performance.getEntriesByType("navigation")[0];
  const paint = performance.getEntriesByName("first-contentful-paint")[0];
  return {
    domInteractive: Math.round(nav.domInteractive),
    domContentLoaded: Math.round(nav.domContentLoadedEventEnd),
    load: Math.round(nav.loadEventEnd),
    firstContentfulPaint: paint ? Math.round(paint.startTime) : null,
    domNodes: document.querySelectorAll("*").length,
    heapMB: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : null,
  };
});
console.log(JSON.stringify({ toFirstPaint, ...metrics }, null, 2));
await browser.close();
