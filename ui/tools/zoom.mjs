import puppeteer from "puppeteer";
const [url, out, x, y, w, h, tab = ""] = process.argv.slice(2);
const b = await puppeteer.launch({ headless: true, args: ["--no-sandbox", "--disable-gpu"] });
const p = await b.newPage();
await p.setViewport({ width: 1440, height: 900, deviceScaleFactor: 3 });
await p.goto(url, { waitUntil: "networkidle2" });
await p.waitForSelector(".app");
if (tab) {
  await p.evaluate((t) => {
    [...document.querySelectorAll(".nav-item")].find((n) => (n.textContent ?? "").toLowerCase().includes(t))?.click();
  }, tab);
  await new Promise((r) => setTimeout(r, 700));
}
await p.screenshot({ path: out, clip: { x: +x, y: +y, width: +w, height: +h } });
await b.close();
console.log("clipped", out);
