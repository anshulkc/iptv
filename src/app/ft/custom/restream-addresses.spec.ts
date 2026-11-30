import { NetworkInfo } from "../../models/networkInfo";
import { restreamAddresses } from "./restream-addresses";

describe("restreamAddresses", () => {
  const network = {
    port: 3000,
    local_ips: ["http://192.168.1.2:3000/stream.m3u8"],
    wan_ip: "http://203.0.113.5:3000/stream.m3u8",
  } as unknown as NetworkInfo;

  it("passes the backend's addresses through untouched", () => {
    expect(restreamAddresses(network).map((a) => a.url)).toEqual([
      "http://192.168.1.2:3000/stream.m3u8",
      "http://203.0.113.5:3000/stream.m3u8",
    ]);
  });

  it("never wraps an address a second time", () => {
    for (const { url } of restreamAddresses(network)) {
      expect(url.match(/http:\/\//g)?.length).toBe(1);
      expect(url).not.toContain("[");
    }
  });

  it("is empty before the network is known", () => {
    expect(restreamAddresses(null)).toEqual([]);
  });
});
