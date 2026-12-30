import { localeTag } from "./i18n";

const TIME: Intl.DateTimeFormatOptions = {
  hour: "2-digit",
  minute: "2-digit",
  hourCycle: "h23",
};
const today = new Intl.DateTimeFormat(localeTag(), TIME);
const another = new Intl.DateTimeFormat(localeTag(), {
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

/** The day and the time to the second, and the time alone: by a day of
 *  24 hours in every language, as the times beside them are. */
export const dateTime = (at: Date | number | string) =>
  new Date(at).toLocaleString(localeTag(), { hourCycle: "h23" });
export const clockTime = (at: Date | number | string) =>
  new Date(at).toLocaleTimeString(localeTag(), { hourCycle: "h23" });
