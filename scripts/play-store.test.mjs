import crypto from "node:crypto";
import { describe, expect, it } from "vitest";
import { serviceJwt, sha256Of, trackRelease, versionMismatch } from "./play-store.mjs";

describe("the Play Store upload", () => {
  it("refuses a bundle whose app and core versions differ", () => {
    const cargo = (v) => `[package]\nname = "jagnar_phone"\nversion = "${v}"\n`;
    expect(versionMismatch("name: jagnar\nversion: 0.1.9+11\n", cargo("0.1.9"))).toBeNull();
    expect(versionMismatch("version: 0.1.9+10\n", cargo("0.1.8"))).toContain("0.1.8");
    expect(versionMismatch("name: jagnar\n", cargo("0.1.9"))).toContain("not found");
  });

  it("signs the service account's token request so Google's public key checks it", () => {
    const { privateKey, publicKey } = crypto.generateKeyPairSync("rsa", { modulusLength: 2048 });
    const account = {
      client_email: "uploader@test.iam.gserviceaccount.com",
      private_key: privateKey.export({ type: "pkcs8", format: "pem" }),
    };
    const jwt = serviceJwt(account, 1000);
    const [head, claims, signature] = jwt.split(".");
    expect(JSON.parse(Buffer.from(claims, "base64url").toString())).toEqual({
      iss: "uploader@test.iam.gserviceaccount.com",
      scope: "https://www.googleapis.com/auth/androidpublisher",
      aud: "https://oauth2.googleapis.com/token",
      iat: 1000,
      exp: 4600,
    });
    expect(
      crypto.createVerify("RSA-SHA256").update(`${head}.${claims}`).verify(publicKey, signature, "base64url"),
    ).toBe(true);
  });

  it("refuses a key file without its email or private key", () => {
    expect(() => serviceJwt({ client_email: "x" }, 0)).toThrow(/private_key/);
  });

  it("a release is sent out, or kept as a draft for an app not yet reviewed", () => {
    expect(trackRelease("internal", 7)).toEqual({
      track: "internal",
      releases: [{ versionCodes: ["7"], status: "completed" }],
    });
    expect(trackRelease("internal", 7, { draft: true, notes: "First test" }).releases[0]).toEqual({
      versionCodes: ["7"],
      status: "draft",
      releaseNotes: [{ language: "en-US", text: "First test" }],
    });
  });

  it("reads the certificate fingerprint from keytool's text", () => {
    const fp = Array.from({ length: 32 }, (_, i) => i.toString(16).padStart(2, "0").toUpperCase()).join(":");
    expect(sha256Of(`Certificate fingerprints:\n\t SHA1: AA\n\t SHA256: ${fp.toLowerCase()}\n`)).toBe(fp);
    expect(sha256Of("no fingerprint")).toBeNull();
  });
});
