// Servo 0.9 closes a dropdown when it receives focus, which the click that opens it
// also causes. Focusing it first keeps the list open.
addEventListener("mousedown", (event) => {
  const select = event.composedPath().find((node) => node.localName === "select");
  if (event.button === 0 && select && !select.matches(":focus")) select.focus();
}, true);
