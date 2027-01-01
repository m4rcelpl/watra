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

light.addEventListener("change", () => send("to-light", 400));

// Like a real gate relay: one press is one impulse. The gate closes by itself.
let closing;
function openGarage() {
  send("to-garage", 560);
  house.classList.add("open");
  clearTimeout(closing);
  closing = setTimeout(() => house.classList.remove("open"), 6000);
}
garage.addEventListener("click", openGarage);

// A tap on the house switches the light, a tap on the drawn garage opens it.
house.querySelector("label").addEventListener("click", (event) => {
  const x = event.offsetX / event.target.offsetWidth;
  const y = event.offsetY / event.target.offsetHeight;
  if (x < 0.71 || x > 0.94 || y < 0.3 || y > 0.66) return;
  event.preventDefault();
  openGarage();
});
