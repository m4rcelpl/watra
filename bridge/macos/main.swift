// Bluetooth helper of the Watra hub.
//
// macOS lets only an application with the user's consent use Bluetooth, so this is one. It
// carries bytes between the hub (a Unix socket) and the devices. The bytes are encrypted
// end to end and mean nothing here.
//
// Frames on the socket, both ways: [length u16][type u8][peer 16][data], little-endian.

import CoreBluetooth
import Foundation

let service = CBUUID(string: "77617472-6101-4B1D-8E5A-2F0C9D3AB7E1")
let rx = CBUUID(string: "77617472-6102-4B1D-8E5A-2F0C9D3AB7E1")
let tx = CBUUID(string: "77617472-6103-4B1D-8E5A-2F0C9D3AB7E1")

enum Up: UInt8 { case state = 1, found, ready, data, gone }
enum Down: UInt8 { case connect = 1, data, disconnect }

final class Peer {
    let peripheral: CBPeripheral
    var input: CBCharacteristic?
    var queue: [Data] = []
    init(_ p: CBPeripheral) { peripheral = p }
}

/// More than any home has. Somebody near can invent devices without end.
let mostPeers = 64

final class Bridge: NSObject, CBCentralManagerDelegate, CBPeripheralDelegate {
    let socket: Int32
    var central: CBCentralManager!
    var peers: [UUID: Peer] = [:]

    init(socket: Int32) {
        self.socket = socket
        super.init()
        central = CBCentralManager(delegate: self, queue: .main)
        // Reports are given once per scan, so scan again for devices that came back.
        Timer.scheduledTimer(withTimeInterval: 5, repeats: true) { _ in self.scan() }
        Thread.detachNewThread { self.listen() }
    }

    // Socket.

    func send(_ kind: Up, _ peer: UUID?, _ data: Data = Data()) {
        let id = (peer ?? UUID(uuid: (0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0))).uuid
        let length = UInt16(17 + data.count)
        var frame = Data([UInt8(length & 255), UInt8(length >> 8), kind.rawValue])
        withUnsafeBytes(of: id) { frame.append(contentsOf: $0) }
        frame.append(data)
        frame.withUnsafeBytes { bytes in
            var at = 0
            while at < bytes.count {
                let n = write(socket, bytes.baseAddress! + at, bytes.count - at)
                if n <= 0 { exit(0) }
                at += n
            }
        }
    }

    func readExactly(_ count: Int) -> Data {
        var data = Data(count: count)
        var at = 0
        while at < count {
            let n = data.withUnsafeMutableBytes { read(socket, $0.baseAddress! + at, count - at) }
            if n <= 0 { exit(0) } // the hub is gone
            at += n
        }
        return data
    }

    func listen() {
        while true {
            let head = readExactly(2)
            let body = readExactly(Int(head[0]) | Int(head[1]) << 8)
            guard body.count >= 17, let kind = Down(rawValue: body[0]) else { continue }
            let id = body[1..<17].withUnsafeBytes { UUID(uuid: $0.loadUnaligned(as: uuid_t.self)) }
            let data = Data(body[17...])
            DispatchQueue.main.async { self.command(kind, id, data) }
        }
    }

    func command(_ kind: Down, _ id: UUID, _ data: Data) {
        guard let peer = peers[id] else { return }
        switch kind {
        case .connect:
            if peer.peripheral.state == .disconnected { central.connect(peer.peripheral) }
        case .disconnect:
            central.cancelPeripheralConnection(peer.peripheral)
        case .data:
            peer.queue.append(data)
            flush(peer)
        }
    }

    func flush(_ peer: Peer) {
        guard let input = peer.input else { return peer.queue.removeAll() }
        while !peer.queue.isEmpty, peer.peripheral.canSendWriteWithoutResponse {
            peer.peripheral.writeValue(peer.queue.removeFirst(), for: input, type: .withoutResponse)
        }
    }

    // Bluetooth.

    func scan() {
        if central.state == .poweredOn { central.scanForPeripherals(withServices: [service]) }
    }

    func centralManagerDidUpdateState(_ central: CBCentralManager) {
        let state: UInt8 =
            switch central.state {
            case .poweredOn: 1
            case .unauthorized: 2
            case .poweredOff: 3
            case .unsupported: 4
            default: 0
            }
        send(.state, nil, Data([state]))
        if state != 1 {
            peers.keys.forEach { send(.gone, $0) }
            peers.removeAll()
        }
        scan()
    }

    func centralManager(
        _ central: CBCentralManager, didDiscover p: CBPeripheral, advertisementData: [String: Any], rssi: NSNumber
    ) {
        guard let name = advertisementData[CBAdvertisementDataLocalNameKey] as? String ?? p.name else { return }
        if peers[p.identifier] == nil {
            if peers.count >= mostPeers {
                // A real one is found again at the next scan.
                guard let old = peers.first(where: { $0.value.peripheral.state == .disconnected }) else { return }
                peers[old.key] = nil
                send(.gone, old.key)
            }
            p.delegate = self
            peers[p.identifier] = Peer(p)
        }
        if p.state == .disconnected { send(.found, p.identifier, Data(name.utf8)) }
    }

    func centralManager(_ central: CBCentralManager, didConnect p: CBPeripheral) {
        p.discoverServices([service])
    }

    func gone(_ p: CBPeripheral) {
        peers[p.identifier] = nil
        send(.gone, p.identifier)
        scan()
    }
    func centralManager(_ central: CBCentralManager, didFailToConnect p: CBPeripheral, error: Error?) { gone(p) }
    func centralManager(_ central: CBCentralManager, didDisconnectPeripheral p: CBPeripheral, error: Error?) { gone(p) }

    func peripheral(_ p: CBPeripheral, didDiscoverServices error: Error?) {
        guard let s = p.services?.first(where: { $0.uuid == service }) else {
            return central.cancelPeripheralConnection(p)
        }
        p.discoverCharacteristics([rx, tx], for: s)
    }

    func peripheral(_ p: CBPeripheral, didDiscoverCharacteristicsFor s: CBService, error: Error?) {
        guard let input = s.characteristics?.first(where: { $0.uuid == rx }),
            let output = s.characteristics?.first(where: { $0.uuid == tx })
        else { return central.cancelPeripheralConnection(p) }
        peers[p.identifier]?.input = input
        p.setNotifyValue(true, for: output)
    }

    func peripheral(_ p: CBPeripheral, didUpdateNotificationStateFor c: CBCharacteristic, error: Error?) {
        guard error == nil, c.isNotifying else { return central.cancelPeripheralConnection(p) }
        let size = UInt16(p.maximumWriteValueLength(for: .withoutResponse))
        send(.ready, p.identifier, Data([UInt8(size & 255), UInt8(size >> 8)]))
    }

    func peripheral(_ p: CBPeripheral, didUpdateValueFor c: CBCharacteristic, error: Error?) {
        if let value = c.value, c.uuid == tx { send(.data, p.identifier, value) }
    }

    func peripheralIsReady(toSendWriteWithoutResponse p: CBPeripheral) {
        if let peer = peers[p.identifier] { flush(peer) }
    }
}

func connect(to path: String) -> Int32? {
    var address = sockaddr_un()
    address.sun_family = sa_family_t(AF_UNIX)
    let bytes = Array(path.utf8)
    guard bytes.count < MemoryLayout.size(ofValue: address.sun_path) else { return nil }
    withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: bytes) }
    let s = Darwin.socket(AF_UNIX, SOCK_STREAM, 0)
    let result = withUnsafePointer(to: &address) {
        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
            Darwin.connect(s, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
        }
    }
    return result == 0 ? s : nil
}

signal(SIGPIPE, SIG_IGN)
guard CommandLine.arguments.count == 2, let s = connect(to: CommandLine.arguments[1]) else {
    FileHandle.standardError.write(Data("usage: WatraBluetooth <socket of the hub>\n".utf8))
    exit(1)
}
let bridge = Bridge(socket: s)
RunLoop.main.run()
