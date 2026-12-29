const TIME: Intl.DateTimeFormatOptions = {
  hour: "2-digit",
  minute: "2-digit",
  hour12: false,
};
const today = new Intl.DateTimeFormat("zh-CN", TIME);
const another = new Intl.DateTimeFormat("zh-CN", {
  month: "2-digit",
  day: "2-digit",
  ...TIME,
});

/** A time to the minute, with its day only where that is not today. */
export const shortTime = (at: number) =>
  (new Date(at).toDateString() === new Date().toDateString()
    ? today
    : another
  ).format(at);
