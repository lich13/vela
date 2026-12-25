/** Whether an address is on DeepSeek's own API host, whatever its path; one that is no address is not. */
export const isDeepSeekOfficial = (baseUrl: string): boolean => {
  try {
    return new URL(baseUrl).hostname === "api.deepseek.com";
  } catch {
    return false;
  }
};
