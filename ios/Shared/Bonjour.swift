import Foundation

/// Finds nearby devices and announces this one through the system's Bonjour service.
/// `NetService` is used because it can announce a port that the Rust engine listens on.
/// Use from the main thread only.
final class Bonjour: NSObject, NetServiceBrowserDelegate, NetServiceDelegate {
    private static let type = "_FC9F5ED42C8A._tcp."

    var onFound: ((_ instance: String, _ txt: String?, _ addresses: [String]) -> Void)?
    var onLost: ((_ instance: String) -> Void)?
    /// `true` when iOS refuses, almost always because Local Network access is off.
    var onBlocked: ((Bool) -> Void)?

    /// iOS found our own announcement, which proves that Local Network access is on.
    var onSeesItself: (() -> Void)?

    private var browser: NetServiceBrowser?
    private var found: [String: NetService] = [:]
    private var published: (service: NetService, ad: Advertisement)?

    func startBrowsing() {
        guard browser == nil else { return }
        let browser = NetServiceBrowser()
        browser.delegate = self
        self.browser = browser
        browser.searchForServices(ofType: Self.type, inDomain: "local.")
    }

    func announce(_ ad: Advertisement?) {
        guard ad != published?.ad else { return }
        // A changed name or code only needs a new TXT record; the service itself stays up.
        if let ad, let current = published, current.ad.instanceName == ad.instanceName, current.ad.port == ad.port {
            current.service.setTXTRecord(Self.record(ad))
            published?.ad = ad
            return
        }
        published?.service.delegate = nil
        published?.service.stop()
        published = nil
        guard let ad else { return }
        let service = NetService(domain: "local.", type: Self.type, name: ad.instanceName, port: ad.port)
        service.delegate = self
        service.setTXTRecord(Self.record(ad))
        service.publish(options: .noAutoRename)
        published = (service, ad)
    }

    func stop() {
        announce(nil)
        browser?.delegate = nil
        browser?.stop()
        browser = nil
        for service in found.values { forget(service) }
        found = [:]
    }

    private func forget(_ service: NetService) {
        service.delegate = nil
        service.stopMonitoring()
        service.stop()
    }

    // MARK: Browsing

    func netServiceBrowserWillSearch(_ browser: NetServiceBrowser) { onBlocked?(false) }
    func netServiceBrowser(_ browser: NetServiceBrowser, didNotSearch error: [String: NSNumber]) {
        onBlocked?(true)
        searchAgain(browser)
    }
    /// `stop` clears the delegate first, so this only runs when iOS ended the search by itself.
    func netServiceBrowserDidStopSearch(_ browser: NetServiceBrowser) { searchAgain(browser) }

    private func searchAgain(_ ended: NetServiceBrowser) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 3) { [weak self] in
            guard let self, self.browser === ended else { return }
            self.browser = nil
            startBrowsing()
        }
    }

    func netServiceBrowser(_ browser: NetServiceBrowser, didFind service: NetService, moreComing: Bool) {
        guard service.name != published?.ad.instanceName else { onSeesItself?(); return }
        found[service.name].map(forget)
        found[service.name] = service
        service.delegate = self
        service.resolve(withTimeout: 10)
        service.startMonitoring()
    }

    func netServiceBrowser(_ browser: NetServiceBrowser, didRemove service: NetService, moreComing: Bool) {
        found.removeValue(forKey: service.name).map(forget)
        onLost?(service.name)
    }

    func netServiceDidResolveAddress(_ service: NetService) { report(service, txt: service.txtRecordData()) }

    /// An Android phone that scans our code re-announces itself with a new TXT record.
    func netService(_ service: NetService, didUpdateTXTRecord data: Data) { report(service, txt: data) }

    func netService(_ service: NetService, didNotResolve error: [String: NSNumber]) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 3) { [weak self, weak service] in
            guard let self, let service, found[service.name] === service else { return }
            service.resolve(withTimeout: 10)
        }
    }

    private func report(_ service: NetService, txt: Data?) {
        let addresses = (service.addresses ?? []).compactMap(Self.address)
        // The TXT record carries the device's name and can arrive after its address.
        guard !addresses.isEmpty, let info = txt.flatMap({ Self.value(of: "n", in: $0) }) else { return }
        // IPv4 first: some phones announce IPv6 addresses they don't accept connections on.
        let ordered = addresses.filter { !$0.hasPrefix("[") } + addresses.filter { $0.hasPrefix("[") }
        onFound?(service.name, info, ordered)
    }

    // MARK: Formats

    private static func record(_ ad: Advertisement) -> Data {
        NetService.data(fromTXTRecord: ["n": Data(ad.txtN.utf8)])
    }

    /// Reads one key from a TXT record. `NetService.dictionary(fromTXTRecord:)` can crash on keys
    /// without a value, and this data comes from any device on the network.
    static func value(of key: String, in record: Data) -> String? {
        var rest = record[...]
        while let length = rest.popFirst() {
            let entry = rest.prefix(Int(length))
            rest = rest.dropFirst(Int(length))
            guard let split = entry.firstIndex(of: UInt8(ascii: "=")) else { continue }
            if String(decoding: entry[..<split], as: UTF8.self).lowercased() == key {
                return String(decoding: entry[(split + 1)...], as: UTF8.self)
            }
        }
        return nil
    }

    /// "192.168.1.5:80" or "[2001:db8::1]:80". Link-local IPv6 needs an interface, so it is skipped.
    private static func address(_ data: Data) -> String? {
        data.withUnsafeBytes { raw -> String? in
            guard let base = raw.baseAddress, raw.count >= MemoryLayout<sockaddr>.size else { return nil }
            let socket = base.assumingMemoryBound(to: sockaddr.self)
            var host = [CChar](repeating: 0, count: Int(NI_MAXHOST))
            var port = [CChar](repeating: 0, count: Int(NI_MAXSERV))
            guard getnameinfo(socket, socklen_t(raw.count), &host, socklen_t(host.count), &port, socklen_t(port.count),
                              NI_NUMERICHOST | NI_NUMERICSERV) == 0 else { return nil }
            let name = String(cString: host), number = String(cString: port)
            if socket.pointee.sa_family == sa_family_t(AF_INET) { return "\(name):\(number)" }
            return name.contains("%") || name.hasPrefix("fe80") ? nil : "[\(name)]:\(number)"
        }
    }
}
