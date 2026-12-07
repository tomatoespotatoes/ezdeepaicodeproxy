import puppeteer from "puppeteer";
const b = await puppeteer.launch({ headless: true, args: ["--no-sandbox", "--disable-gpu"] });
const p = await b.newPage();
await p.setViewport({ width: 1440, height: 900 });
await p.goto("http://127.0.0.1:8788/", { waitUntil: "networkidle2" });
await p.waitForSelector(".app");
await p.evaluate(() => {
  [...document.querySelectorAll(".btn")].find((n) => (n.textContent ?? "").includes("Appearance"))?.click();
});
await new Promise((r) => setTimeout(r, 600));
const info = await p.evaluate(() => {
  const pop = document.querySelector(".pop");
  if (!pop) return "no pop";
  const r = pop.getBoundingClientRect();
  return {
    rect: [Math.round(r.x), Math.round(r.y), Math.round(r.width), Math.round(r.height)],
    children: [...pop.children].map((c) => ({ cls: c.className, txt: (c.textContent ?? "").slice(0, 24) })),
  };
});
console.log(JSON.stringify(info, null, 1));
await b.close();
