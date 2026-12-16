import AVFoundation
import Foundation

final class Speech {
    private let audio = AVAudioEngine()
    var samples = [Int16]()
    var quiet = 0
    var speaking = false
    var ticket: String?
    var lastSound = 0.0
    var started = false
    var manual = false
    var overflow = false
    func takeRecording() -> Data? {
        guard manual,!overflow,samples.count>=3200,samples.contains(where:{abs(Int($0))>400}) else {return nil}
        return Self.wav(samples)
    }
    var onChunk: ((Data,String)->Void)?
    var end: ((String,Bool,Double)->Void)?
    var level: ((CGFloat)->Void)?
    func start() throws {
        let input = audio.inputNode
        let fmt = input.outputFormat(forBus:0)
        guard fmt.sampleRate >= 16000,fmt.channelCount>0 else {throw NSError(domain:"Mic",code:1)}
        let ratio = fmt.sampleRate/16000
        var block = [Int16]()
        var pos = 0.0
        input.installTap(onBus:0,bufferSize:AVAudioFrameCount(fmt.sampleRate*0.02),format:fmt) { [weak self] buffer,_ in
            guard let channel = buffer.floatChannelData?[0] else {return}
            while pos < Double(buffer.frameLength) {
                block.append(Int16(max(-32767,min(32767,channel[Int(pos)]*32767))))
                pos += ratio
                if block.count == 512 {
                    let pcm = block
                    block.removeAll(keepingCapacity:true)
                    DispatchQueue.main.async { self?.feed(pcm) }
                }
            }
            pos -= Double(buffer.frameLength)
        }
        do { try audio.start(); started = true }
        catch { input.removeTap(onBus:0); throw error }
    }
    func stop() {
        if started { audio.stop();audio.inputNode.removeTap(onBus:0) }
        started = false;manual=false;overflow=false
        if let key = ticket {end?(key,false,0)}
        ticket = nil; samples.removeAll(); quiet = 0; speaking = false
    }
    func feed(_ block:[Int16]) {
        guard started else {return}
        let rms = sqrt(block.reduce(0.0){$0 + Double($1)*Double($1)}/Double(block.count))/32768
        level?(min(1,rms*10))
        if manual {
            if samples.count+block.count<=255_978 {samples += block}
            else {overflow=true}
            return
        }
        samples += block
        if !speaking && rms < 0.018 {
            if samples.count>2560 {samples.removeFirst(512)}
            return
        }
        speaking = true
        if rms < 0.012 {quiet += 1}
        else {
            lastSound = ProcessInfo.processInfo.systemUptime; quiet = 0
            if let key = ticket { end?(key,false,0); ticket = nil }
        }
        if quiet == 2 && samples.count >= 9*512 && samples.count < 297*512 {
            let key = UUID().uuidString
            ticket = key
            onChunk?(Self.wav(samples),key)
        }
        if quiet >= 5 || samples.count >= 300*512 {
            if let key = ticket {end?(key,quiet>=5,lastSound)}
            ticket=nil; samples.removeAll(); quiet=0; speaking=false
        }
    }
    static func wav(_ pcm:[Int16])->Data {
        let size = UInt32(pcm.count*2)
        var data = Data("RIFF".utf8)
        func write<T>(_ value:T) {withUnsafeBytes(of:value){data.append(contentsOf:$0)}}
        write(UInt32(36)+size);data.append(Data("WAVEfmt ".utf8))
        write(UInt32(16));write(UInt16(1));write(UInt16(1));write(UInt32(16000))
        write(UInt32(32000));write(UInt16(2));write(UInt16(16))
        data.append(Data("data".utf8));write(size)
        pcm.withUnsafeBytes { data.append(contentsOf:$0) }
        return data
    }
}
