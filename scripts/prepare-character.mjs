import fs from 'node:fs';
import path from 'node:path';
import { createCanvas, loadImage } from '@napi-rs/canvas';

const root = path.resolve(import.meta.dirname, '..');
const source = path.join(root, 'assets', 'tb-ji-source.png');
const output = path.join(root, 'assets', 'tb-ji.png');

if (!fs.existsSync(source)) throw new Error(`Missing character art: ${source}`);

const image = await loadImage(source);
const canvas = createCanvas(image.width, image.height);
const context = canvas.getContext('2d');
context.drawImage(image, 0, 0);
const pixels = context.getImageData(0, 0, image.width, image.height);
const { width, height } = image;
const cornerSamples = [[0, 0], [width - 1, 0], [0, height - 1], [width - 1, height - 1]].map(([x, y]) => {
  const index = (y * width + x) * 4;
  return [pixels.data[index], pixels.data[index + 1], pixels.data[index + 2]];
});
const background = cornerSamples.reduce((sum, sample) => sum.map((value, index) => value + sample[index] / cornerSamples.length), [0, 0, 0]);
const distanceToBackground = (x, y) => {
  const index = (y * width + x) * 4;
  const red = pixels.data[index];
  const green = pixels.data[index + 1];
  const blue = pixels.data[index + 2];
  return Math.hypot(red - background[0], green - background[1], blue - background[2]);
};
const isBackground = (x, y) => distanceToBackground(x, y) < 42;
const visited = new Uint8Array(width * height);
const queue = [];
const enqueue = (x, y) => {
  const key = y * width + x;
  if (visited[key] || !isBackground(x, y)) return;
  visited[key] = 1;
  queue.push(key);
};
for (let x = 0; x < width; x += 1) {
  enqueue(x, 0);
  enqueue(x, height - 1);
}
for (let y = 1; y < height - 1; y += 1) {
  enqueue(0, y);
  enqueue(width - 1, y);
}
for (let cursor = 0; cursor < queue.length; cursor += 1) {
  const key = queue[cursor];
  const x = key % width;
  const y = Math.floor(key / width);
  pixels.data[key * 4 + 3] = 0;
  if (x > 0) enqueue(x - 1, y);
  if (x + 1 < width) enqueue(x + 1, y);
  if (y > 0) enqueue(x, y - 1);
  if (y + 1 < height) enqueue(x, y + 1);
}
context.putImageData(pixels, 0, 0);
fs.writeFileSync(output, canvas.toBuffer('image/png'));
