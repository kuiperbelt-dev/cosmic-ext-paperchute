#!/usr/bin/env python3
"""A made-up eSCL scanner on 127.0.0.1, for the tests of the road through sane-airscan.

    fake-escl.py PICTURE.jpg [--feeder N] [--jam-after N] [--delay SECONDS] [--no-state] [--log FILE]

Prints its port, then answers until killed. Every page is PICTURE.jpg. The feeder holds N
sheets (3 unless said); with --jam-after it jams when that many have come; with --no-state its
status does not tell what the feeder holds. With --delay each page
is sent that long after it is asked for. With --log every DELETE of a job is noted in FILE.
"""
import argparse
import http.server
import time

NS = ('xmlns:scan="http://schemas.hp.com/imaging/escl/2011/05/03" '
      'xmlns:pwg="http://www.pwg.org/schemas/2010/12/sm"')


def input_caps(height, resolutions):
    modes = "".join(f"<scan:ColorMode>{m}</scan:ColorMode>"
                    for m in ("BlackAndWhite1", "Grayscale8", "RGB24"))
    res = "".join(f"<scan:DiscreteResolution><scan:XResolution>{d}</scan:XResolution>"
                  f"<scan:YResolution>{d}</scan:YResolution></scan:DiscreteResolution>"
                  for d in resolutions)
    return (
        "<scan:MinWidth>16</scan:MinWidth><scan:MaxWidth>2550</scan:MaxWidth>"
        f"<scan:MinHeight>16</scan:MinHeight><scan:MaxHeight>{height}</scan:MaxHeight>"
        "<scan:MaxScanRegions>1</scan:MaxScanRegions><scan:SettingProfiles><scan:SettingProfile>"
        f"<scan:ColorModes>{modes}</scan:ColorModes>"
        "<scan:DocumentFormats><pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat>"
        "</scan:DocumentFormats>"
        f"<scan:SupportedResolutions><scan:DiscreteResolutions>{res}"
        "</scan:DiscreteResolutions></scan:SupportedResolutions>"
        "</scan:SettingProfile></scan:SettingProfiles>")


# In 300ths of an inch: the glass is 297 mm long and fine, the feeder 14 inches and coarser.
GLASS = input_caps(3508, (100, 200, 300, 600, 1200))
FEEDER = input_caps(4200, (100, 200, 300, 600))
CAPABILITIES = (
    f'<?xml version="1.0" encoding="UTF-8"?><scan:ScannerCapabilities {NS}>'
    "<pwg:Version>2.63</pwg:Version><pwg:MakeAndModel>Example Paper Mill</pwg:MakeAndModel>"
    f"<scan:Platen><scan:PlatenInputCaps>{GLASS}</scan:PlatenInputCaps></scan:Platen>"
    f"<scan:Adf><scan:AdfSimplexInputCaps>{FEEDER}</scan:AdfSimplexInputCaps>"
    "<scan:FeederCapacity>50</scan:FeederCapacity></scan:Adf>"
    "</scan:ScannerCapabilities>")


class Scanner:
    def __init__(self, picture, sheets, jam_after, delay, log):
        self.picture, self.sheets, self.jam_after = picture, sheets, jam_after
        self.delay, self.log = delay, log
        self.fed = 0
        self.jammed = False
        self.jobs = {}

    def status(self):
        if self.jammed:
            feeder = "ScannerAdfJam"
        elif self.fed >= self.sheets:
            feeder = "ScannerAdfEmpty"
        else:
            feeder = "ScannerAdfLoaded"
        return (f'<?xml version="1.0" encoding="UTF-8"?><scan:ScannerStatus {NS}>'
                "<pwg:Version>2.63</pwg:Version><pwg:State>Idle</pwg:State>"
                + (f"<scan:AdfState>{feeder}</scan:AdfState>" if self.state else "")
                + "</scan:ScannerStatus>")


def handler(scanner):
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, *args):
            pass

        def answer(self, code, body=b"", kind="text/xml", more=()):
            self.send_response(code)
            self.send_header("Content-Type", kind)
            self.send_header("Content-Length", str(len(body)))
            for name, value in more:
                self.send_header(name, value)
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            path = self.path.rstrip("/")
            if path.endswith("/ScannerCapabilities"):
                self.answer(200, CAPABILITIES.encode())
            elif path.endswith("/ScannerStatus"):
                self.answer(200, scanner.status().encode())
            elif path.endswith("/NextDocument"):
                self.next_document(path.split("/")[-2])
            else:
                self.answer(404)

        def next_document(self, job):
            state = scanner.jobs.get(job)
            time.sleep(scanner.delay)
            if state is None:
                self.answer(404)
            elif state["feeder"]:
                if scanner.jam_after is not None and scanner.fed >= scanner.jam_after:
                    scanner.jammed = True
                    self.answer(503)
                elif scanner.fed >= scanner.sheets:
                    self.answer(404)
                else:
                    scanner.fed += 1
                    self.answer(200, scanner.picture, "image/jpeg")
            elif state["given"]:
                self.answer(404)
            else:
                state["given"] = True
                self.answer(200, scanner.picture, "image/jpeg")

        def do_POST(self):
            asked = self.rfile.read(int(self.headers.get("Content-Length", 0)))
            job = str(len(scanner.jobs) + 1)
            scanner.jobs[job] = {"feeder": b"Feeder" in asked, "given": False}
            here = f"http://127.0.0.1:{self.server.server_port}/eSCL/ScanJobs/{job}"
            self.answer(201, more=[("Location", here)])

        def do_DELETE(self):
            if scanner.log:
                with open(scanner.log, "a") as log:
                    log.write("DELETE\n")
            self.answer(200)

    return Handler


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("picture")
    parser.add_argument("--feeder", type=int, default=3)
    parser.add_argument("--jam-after", type=int)
    parser.add_argument("--delay", type=float, default=0)
    parser.add_argument("--no-state", action="store_true")
    parser.add_argument("--log")
    args = parser.parse_args()
    with open(args.picture, "rb") as file:
        picture = file.read()
    scanner = Scanner(picture, args.feeder, args.jam_after, args.delay, args.log)
    scanner.state = not args.no_state
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler(scanner))
    print(server.server_port, flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
