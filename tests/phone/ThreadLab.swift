import SwiftUI

// An offline test surface. Posting appends to an in-memory thread only.
@main struct ThreadLab: App {
    var body: some Scene { WindowGroup { ThreadView() } }
}
struct ThreadView: View {
    @State private var rows = ["Morgan","Jamie","Riley"]
    let bodies = ["Morgan":"Which trail did you take?", "Jamie":"Was the lake cold?", "Riley":"Where was this filmed?"]
    @State private var selected = ""
    @State private var draft = ""
    @State private var sent = [String:[String]]()
    @FocusState private var editing:Bool
    var body: some View {
        VStack(alignment:.leading,spacing:12) {
            Text("Trail notes").font(.title.bold())
            HStack {
                Text("3 comments").font(.headline)
                Spacer()
                Button("Reorder"){ rows.swapAt(0,1) }
                Button("Reset"){ selected="";draft="";sent=[:];editing=false;rows.sort();rows.swapAt(0,1) }
            }
            ScrollView {
                VStack(alignment:.leading,spacing:14) {
                    ForEach(rows,id:\.self){ name in
                        VStack(alignment:.leading,spacing:6){
                            Text(name).bold()
                            Text(bodies[name]!)
                            Button("Reply"){ selected=name;editing=true }.disabled(!draft.isEmpty)
                            ForEach(Array((sent[name] ?? []).enumerated()),id:\.offset){ _,line in
                                Text(line).padding(.leading,18)
                            }
                        }.frame(maxWidth:.infinity,alignment:.leading)
                        Divider()
                    }
                }
            }
            if !selected.isEmpty {
                HStack{
                    Text("Replying to "+selected).bold()
                    Spacer()
                    Button("Cancel"){selected="";draft="";editing=false}
                }
                HStack {
                    TextField("Your reply",text:$draft).textFieldStyle(.roundedBorder).focused($editing)
                      .autocorrectionDisabled().textInputAutocapitalization(.never)
                    Button("Send"){sent[selected,default:[]].append(draft);draft="";selected="";editing=false}
                      .disabled(draft.isEmpty)
                }
            }
        }.padding(20)
    }
}
