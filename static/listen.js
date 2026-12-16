// 32 ms packets at 16 kHz. No audio is passed to the speakers.
class Listen extends AudioWorkletProcessor {
  constructor(){super();this.chunk=new Float32Array(512);this.i=0}
  process(inputs){
    const input=inputs[0]?.[0];
    if(input)for(const v of input){
      this.chunk[this.i++]=v;
      if(this.i===this.chunk.length){this.port.postMessage(this.chunk);this.i=0}
    }
    return true;
  }
}
registerProcessor('listen',Listen);
