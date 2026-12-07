import puppeteer from "puppeteer";
const b = await puppeteer.launch({ headless: true, args: ["--no-sandbox", "--disable-gpu"] });
const p = await b.newPage();
await p.setViewport({ width: 1440, height: 900 });
await p.goto("http://127.0.0.1:8788/", { waitUntil: "networkidle2" });
await p.waitForSelector(".app");

const go = async (tab) => {
  await p.evaluate((t) => {
    [...document.querySelectorAll(".nav-item")].find((n) => (n.textContent ?? "").toLowerCase().includes(t))?.click();
  }, tab);
  await new Promise((r) => setTimeout(r, 700));
};

const box = (sel) => `.then(() => {})`;

// Settings: dt/dd geometry
await go("settings");
const kv = await p.evaluate(() => {
  const rows = [...document.querySelectorAll(".kv dt")].map((dt) => {
    const dd = dt.nextElementSibling;
    const a = dt.getBoundingClientRect();
    const c = dd.getBoundingClientRect();
    return {
      label: dt.textContent,
      dt: [Math.round(a.left), Math.round(a.top), Math.round(a.width)],
      dd: [Math.round(c.left), Math.round(c.top), Math.round(c.width)],
      overlap: Math.round(Math.min(a.right, c.right) - Math.max(a.left, c.left)),
    };
  });
  return rows;
});

// Keys: the meta line children
await go("keys");
const meta = await p.evaluate(() => {
  const line = [...document.querySelectorAll(".row")].find((n) => (n.textContent ?? "").includes("ok "));
  if (!line) return null;
  return [...line.children].map((c) => {
    const r = c.getBoundingClientRect();
    return { t: (c.textContent ?? "").slice(0, 24), x: Math.round(r.left), w: Math.round(r.width) };
  });
});

// Models: header vs body column alignment
await go("models");
const cols = await p.evaluate(() => {
  const th = [...document.querySelectorAll("table.data th")].map((n) => Math.round(n.getBoundingClientRect().left));
  const tr = document.querySelector("table.data tbody tr");
  const td = tr ? [...tr.children].map((n) => Math.round(n.getBoundingClientRect().left)) : [];
  const check = tr?.querySelector("input")?.getBoundingClientRect();
  const idSpan = tr?.querySelector("td:nth-child(2) span")?.getBoundingClientRect();
  return {
    th,
    td,
    checkbox: check ? [Math.round(check.left), Math.round(check.right)] : null,
    id: idSpan ? [Math.round(idSpan.left), Math.round(idSpan.right)] : null,
  };
});

// Overview: sparkline vs its labels
await go("overview");
const spark = await p.evaluate(() => {
  const svg = document.querySelector(".spark")?.getBoundingClientRect();
  const labels = [...document.querySelectorAll(".row-between.label")].map((n) => {
    const r = n.getBoundingClientRect();
    return { t: (n.textContent ?? "").slice(0, 20), top: Math.round(r.top), h: Math.round(r.height) };
  });
  return { svg: svg ? [Math.round(svg.top), Math.round(svg.bottom), Math.round(svg.height)] : null, labels };
});

console.log(JSON.stringify({ kv, meta, cols, spark }, null, 2));
await b.close();
