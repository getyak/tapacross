import AppKit
final class Orb:NSView {
    var amount:CGFloat = 0
    override func draw(_ rect:NSRect){
        let t = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion ? 0 : ProcessInfo.processInfo.systemUptime
        func spot(_ x:Double,_ y:Double,_ radius:Double,_ color:NSColor) {
            let size = radius*(1+0.13*amount)
            let point = NSPoint(x:x,y:y)
            NSGradient(starting:color,ending:color.withAlphaComponent(0))?.draw(fromCenter:point,radius:0,toCenter:point,radius:size,options:[])
        }
        let i=sin(t*2.7)*2.2, j=cos(t*3)*2.6
        spot(29,29,29,.init(srgbRed:0.55,green:0.96,blue:1,alpha:1))
        spot(27+i,34+j,22,.init(srgbRed:0.11,green:0.88,blue:1,alpha:1))
        spot(36-i,28+j,19,.init(srgbRed:0.23,green:0.62,blue:1,alpha:0.99))
        spot(26+i,20-j,18,.init(srgbRed:0.13,green:0.38,blue:0.99,alpha:0.95))
        spot(29+j,28+i,13,.init(srgbRed:0.05,green:0.27,blue:0.79,alpha:0.86))
        spot(29-j,30-i,10,.init(srgbRed:0.32,green:0.78,blue:1,alpha:0.8))
    }
}
