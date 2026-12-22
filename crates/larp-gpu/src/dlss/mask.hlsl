// (From Vilocity a29dc515, GPL-3.0-or-later.) DLSS Super Resolution's bias mask from the title's reactive and
// transparency masks: 1 where DLSS should trust this frame over its history.
Texture2D<float4> reactive : register(t0);
Texture2D<float4> transparency : register(t1);
RWTexture2D<unorm float> bias : register(u0);
cbuffer Shape : register(b0) { uint2 extent; uint given; }

[RootSignature("RootConstants(num32BitConstants=3,b0),DescriptorTable(SRV(t0,numDescriptors=2),UAV(u0))")]
[numthreads(8,8,1)]
void main(uint3 index:SV_DispatchThreadID) {
    uint2 xy = index.xy;
    if (any(xy>=extent)) return;
    float r = (given&1) ? reactive[xy].r : 0;
    float t = (given&2) ? transparency[xy].r : 0;
    // DLSS wants the mask whole: taillights and glowing signs write a faint
    // reactive value, so it counts from a quarter; a NaN compares false.
    bias[xy] = (r>=.25 || t>=.5) ? 1 : 0;
}
