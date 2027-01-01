// The light works without this file. It adds the signal flying to the house, and the garage.
const house = document.querySelector("figure");
const light = document.getElementById("light");
const garage = document.getElementById("garage");
const calm = matchMedia("(prefers-reduced-motion: reduce)");

function send(id, duration) {
  house.classList.add("used"); // No more need to show where to tap.
  if (calm.matches) return;
  const [trail, core, arrival] = document.getElementById(id).children;
  for (const path of [trail, core]) {
    path.animate(
      [
        { opacity: 1, strokeDashoffset: 12 },
        { opacity: 1, strokeDashoffset: -88 },
      ],
      { duration, easing: "ease-in" },
    );
  }
  arrival.animate(
    [
      { opacity: 1, transform: "scale(.2)" },
      { opacity: 0, transform: "scale(1.5)" },
    ],
    { duration: 450, delay: duration - 30, easing: "ease-out" },
  );
}

// Every switch back on counts as one blink. The cat minds the blinking.
let blinks = 0;
light.addEventListener("change", () => {
  send("to-light", 400);
  if (!light.checked) return;
  blinks = (blinks + 1) % 9;
  // It leaves the window, trains if the gym is open, and comes back to sit on the garage.
  if (blinks < 2) delete house.dataset.cat;
  else house.dataset.cat = blinks < 7 ? "gone" : "roof";
  house.toggleAttribute("data-bat", blinks === 5 || blinks === 6);
});

const inside = ["car", "car", "gym", "car", "bonfire"];
const CLOSING = 900; // As long as the gate closes in style.css.
let opened = 0;
let closedAt = -CLOSING;
let timer;

function closeGarage() {
  clearTimeout(timer);
  garage.setAttribute("aria-pressed", "false");
  if (!house.classList.contains("open")) return;
  house.classList.remove("open");
  closedAt = performance.now();
}

// A press opens the gate, the next one closes it at once. Left alone, it closes by itself.
function moveGarage() {
  send("to-garage", 560);
  if (garage.getAttribute("aria-pressed") === "true") return closeGarage();
  garage.setAttribute("aria-pressed", "true");
  const next = inside[opened++ % inside.length];
  // Things change only behind a closed gate, so a quick second press waits until it is down.
  const wait = calm.matches ? 0 : Math.max(0, closedAt + CLOSING - performance.now());
  timer = setTimeout(() => {
    house.dataset.garage = next;
    house.classList.add("open");
    timer = setTimeout(closeGarage, 6000);
  }, wait);
}
garage.addEventListener("click", moveGarage);

// A tap on the house switches the light, a tap on the drawn garage moves its gate.
house.querySelector("label").addEventListener("click", (event) => {
  const x = event.offsetX / event.target.offsetWidth;
  const y = event.offsetY / event.target.offsetHeight;
  if (x < 0.71 || x > 0.94 || y < 0.3 || y > 0.66) return;
  event.preventDefault();
  moveGarage();
});
