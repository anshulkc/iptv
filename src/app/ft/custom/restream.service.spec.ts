import { restreamAddress } from "./restream.service";

describe("restreamAddress", () => {
  it("builds the playlist address for an IPv4 host", () => {
    expect(restreamAddress("192.168.1.20", 3000)).toBe("http://192.168.1.20:3000/stream.m3u8");
  });

  it("brackets an IPv6 host", () => {
    expect(restreamAddress("fe80::1", 8080)).toBe("http://[fe80::1]:8080/stream.m3u8");
  });
});
