// Follows the system until someone presses the button. The choice stays in their browser only.
const root = document.documentElement;
const night = matchMedia("(prefers-color-scheme: dark)");
// Storage throws when the browser blocks it. The button still works then, just until a reload.
const saved = () => {
  try {
    return localStorage.getItem("theme");
  } catch {
    return null;
  }
};
const isDark = () => (root.dataset.theme ? root.dataset.theme === "dark" : night.matches);

const choice = saved();
if (choice === "dark" || choice === "light") root.dataset.theme = choice;

addEventListener("DOMContentLoaded", () => {
  const button = document.getElementById("theme");
  if (!button) return; // The 404 page has none.
  const show = () => {
    button.setAttribute("aria-pressed", String(isDark()));
    // The colour of the browser's own bar has to follow the button too.
    for (const meta of document.querySelectorAll("meta[name=theme-color]")) {
      const forDark = root.dataset.theme ? isDark() : meta.media.includes("dark");
      meta.content = forDark ? "#171613" : "#faf9f5";
    }
  };
  button.hidden = false;
  button.addEventListener("click", () => {
    root.dataset.theme = isDark() ? "light" : "dark";
    try {
      localStorage.setItem("theme", root.dataset.theme);
    } catch {}
    show();
  });
  night.addEventListener("change", show);
  show();
});
