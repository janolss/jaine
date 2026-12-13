"use strict";

// Draws diagrams for the chat in a frame of its own. Mermaid styles the page it measures in, which
// the chat page does not allow, and what it reads is written by a model: the frame is sandboxed,
// holds no token and only hands a picture back.

// A label such as "1. Kvalitet" is a numbered list to Mermaid, which it cannot draw. A space that
// takes no room keeps it text.
function plainNumbers(source) {
  return source.replace(/(["\[({|]\s*\d+[.)])(?=\s)/g, "$1\u200B");
}

// Where a wide diagram is to open: a tree drawn downwards at its topmost node, one drawn sideways at
// its start, and anything else in the middle. Given as a part of the width.
function startAt(source, image, left, width) {
  const direction = /^\s*(?:flowchart|graph)\s+(TD|TB|BT|LR|RL)\b/m.exec(source)?.[1];
  if (direction === "LR") return 0;
  if (direction !== "TD" && direction !== "TB") return 0.5;
  let top = null;
  for (const node of image.querySelectorAll("g.node")) {
    const at = /translate\(\s*(-?[\d.]+)[\s,]+(-?[\d.]+)/.exec(node.getAttribute("transform") || "");
    if (at && (!top || Number(at[2]) < top.y)) top = { x: Number(at[1]), y: Number(at[2]) };
  }
  return top ? (top.x - left) / width : 0.5;
}

// Mermaid's dark theme paints pie slices and mind map branches nearly black on a dark page.
const DARK_SCALE = ["#2f6f8f", "#7a4f9e", "#3f7f5f", "#9a5b34", "#8f3f5f", "#4f62a8", "#6e7f32",
  "#2f7f7f", "#9e4a4a", "#6a5f9f", "#7f6a2f", "#46754f"];
const DARK_COLOURS = Object.fromEntries(DARK_SCALE.flatMap((colour, index) =>
  [[`cScale${index}`, colour], [`pie${index + 1}`, colour]]));

let queue = Promise.resolve();

async function draw(id, source, theme) {
  try {
    mermaid.initialize({ startOnLoad: false, securityLevel: "strict", suppressErrorRendering: true,
      theme: theme === "dark" ? "dark" : "default", htmlLabels: false,
      themeVariables: theme === "dark" ? { ...DARK_COLOURS } : {}, // The default width breaks long words in the middle.
      flowchart: { htmlLabels: false, wrappingWidth: 320 },
      fontFamily: "-apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif" });
    const { svg } = await mermaid.render(`diagram-${id}`, plainNumbers(source));
    const image = new DOMParser().parseFromString(svg, "image/svg+xml").documentElement;
    const [left, , width, height] = (image.getAttribute("viewBox") || "").split(/[\s,]+/).map(Number);
    if (!width || !height) throw new Error("diagrammet har ingen storlek");
    const start = startAt(source, image, left, width);
    // Shown as an image, it needs its size said.
    image.setAttribute("width", width);
    image.setAttribute("height", height);
    parent.postMessage({ id, svg: new XMLSerializer().serializeToString(image), width, height, start }, "*");
  } catch (error) {
    parent.postMessage({ id, error: String(error?.message || error).slice(0, 300) }, "*");
  }
}

addEventListener("message", event => {
  const { id, source, theme } = event.data || {};
  if (event.source !== parent || typeof id !== "number" || typeof source !== "string") return;
  queue = queue.then(() => draw(id, source, theme));
});
parent.postMessage({ ready: true }, "*");
