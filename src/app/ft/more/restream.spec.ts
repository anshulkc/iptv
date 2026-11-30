import { restreamAddresses, restreamFileName } from "./restream";

describe("re-stream addresses", () => {
  it("lists home addresses first, then the public one", () => {
    expect(
      restreamAddresses({ port: 3000, local_ips: ["http://192.168.1.20:3000/stream.m3u8", "http://10.0.0.4:3000/stream.m3u8"], wan_ip: "http://203.0.113.5:3000/stream.m3u8" }),
    ).toEqual([
      { address: "http://192.168.1.20:3000/stream.m3u8", reach: "home" },
      { address: "http://10.0.0.4:3000/stream.m3u8", reach: "home" },
      { address: "http://203.0.113.5:3000/stream.m3u8", reach: "internet" },
    ]);
  });

  it("drops empty and repeated addresses and accepts a list for the public one", () => {
    expect(restreamAddresses({ port: 1, local_ips: ["a", " ", "a"], wan_ip: ["a", "b", ""] })).toEqual([
      { address: "a", reach: "home" },
      { address: "b", reach: "internet" },
    ]);
  });

  it("is empty before the network is known", () => {
    expect(restreamAddresses(null)).toEqual([]);
  });

  it("names the share file after the channel", () => {
    expect(restreamFileName("US: News/HD")).toBe("US_ News_HD_rst.otv");
    expect(restreamFileName(undefined)).toBe("channel_rst.otv");
  });
});
