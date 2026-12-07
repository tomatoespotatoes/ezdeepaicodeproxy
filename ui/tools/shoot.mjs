/**
 * Screenshot the control room in a chosen appearance, and report page errors.
 *
 *   node tools/shoot.mjs <url> <out.png> [theme] [accent] [width] [height]
 *
 * Console errors and failed requests are printed and force a non-zero exit, so
 * a blank-but-pretty PNG cannot pass as a working UI.
 */

import puppeteer from "puppeteer";

const [url, out, theme = "midnight", accent = "blue", width = "1440", height = "900", tab = ""] =
  process.argv.slice(2);

if (!url || !out) {
  console.error("usage: node tools/shoot.mjs <url> <out.png> [theme] [accent] [w] [h]");
  process.exit(2);
}

const browser = await puppeteer.launch({
  headless: true,
  args: ["--no-sandbox", "--disable-gpu", "--force-device-scale-factor=1"],
});

const page = await browser.newPage();
await page.setViewport({ width: Number(width), height: Number(height), deviceScaleFactor: 1 });

const problems = [];
page.on("console", (message) => {
  if (message.type() === "error") problems.push(`console: ${message.text()}`);
});
page.on("pageerror", (error) => problems.push(`pageerror: ${error.message}`));
page.on("requestfailed", (request) =>
  problems.push(`request failed: ${request.url()} ${request.failure()?.errorText ?? ""}`),
);

await page.evaluateOnNewDocument(
  (appearance) => {
    localStorage.setItem("deepai-proxy.appearance", JSON.stringify(appearance));
  },
  { theme, accent, density: "comfortable", motion: true },
);

await page.goto(url, { waitUntil: "networkidle2", timeout: 30_000 });
if (tab !== "raw") {
  await page.waitForSelector(".app", { timeout: 15_000 });
}

if (tab) {
  await page.evaluate((label) => {
    [...document.querySelectorAll(".nav-item")]
      .find((node) => (node.textContent ?? "").toLowerCase().includes(label.toLowerCase()))
      ?.click();
  }, tab);
}
// Let the entry animation and the first poll settle before the capture.
await new Promise((resolve) => setTimeout(resolve, 1200));

const stats = await page.evaluate(() => ({
  theme: document.documentElement.dataset.theme,
  accent: document.documentElement.dataset.accent,
  panels: document.querySelectorAll(".card").length,
  rows: document.querySelectorAll("table.data tbody tr").length,
  title: document.title,
}));

await page.screenshot({ path: out, type: "png" });
await browser.close();

console.log(JSON.stringify({ out, ...stats, problems }, null, 2));
process.exit(problems.length > 0 ? 1 : 0);
