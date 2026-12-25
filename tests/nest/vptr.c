// vptr: scripted pointer.  vptr WxH cmd...   cmds: move X Y | glide X Y MS | down [btn] | up [btn] | sleep MS
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>
#include "vp.h"
static struct zwlr_virtual_pointer_manager_v1 *mgr; static struct wl_seat *seat; static struct zwlr_virtual_pointer_v1 *p; static struct wl_display *d;
static int W, H; static double cx, cy;
static uint32_t now(void){struct timespec t;clock_gettime(CLOCK_MONOTONIC,&t);return t.tv_sec*1000+t.tv_nsec/1000000;}
static void g(void*u,struct wl_registry*r,uint32_t n,const char*i,uint32_t v){(void)u;(void)v;
 if(!strcmp(i,"zwlr_virtual_pointer_manager_v1"))mgr=wl_registry_bind(r,n,&zwlr_virtual_pointer_manager_v1_interface,1);
 if(!strcmp(i,"wl_seat"))seat=wl_registry_bind(r,n,&wl_seat_interface,1);}
static void gr(void*u,struct wl_registry*r,uint32_t n){(void)u;(void)r;(void)n;}
static const struct wl_registry_listener L={g,gr};
static void mv(double x,double y){cx=x;cy=y;zwlr_virtual_pointer_v1_motion_absolute(p,now(),(uint32_t)x,(uint32_t)y,W,H);zwlr_virtual_pointer_v1_frame(p);wl_display_roundtrip(d);}
static int run(int c,char**v);
int main(int c,char**v){ if(c<3||sscanf(v[1],"%dx%d",&W,&H)!=2)return 2; d=wl_display_connect(NULL); if(!d){perror("connect");return 1;}
 struct wl_registry*r=wl_display_get_registry(d);wl_registry_add_listener(r,&L,NULL);wl_display_roundtrip(d); if(!mgr){fprintf(stderr,"no virtual pointer\n");return 1;}
 p=zwlr_virtual_pointer_manager_v1_create_virtual_pointer(mgr,seat);
 if(!strcmp(v[2],"-")){char line[4096];while(fgets(line,sizeof line,stdin)){char*a[256];int n=0;for(char*t=strtok(line," \n");t&&n<256;t=strtok(NULL," \n"))a[n++]=t;run(n,a);printf("ok\n");fflush(stdout);}return 0;}
 run(c-2,v+2);wl_display_roundtrip(d);usleep(50000);return 0;}
static int run(int c,char**v){
 for(int i=0;i<c;i++){
  if(!strcmp(v[i],"move")){mv(atof(v[i+1]),atof(v[i+2]));i+=2;}
  else if(!strcmp(v[i],"glide")){double x0=cx,y0=cy,x=atof(v[i+1]),y=atof(v[i+2]);int ms=atoi(v[i+3]),n=ms/8+1;for(int k=1;k<=n;k++){mv(x0+(x-x0)*k/n,y0+(y-y0)*k/n);usleep(8000);}i+=3;}
  else if(!strcmp(v[i],"down")||!strcmp(v[i],"up")){int dn=v[i][0]=='d';int b=272;if(i+1<c&&atoi(v[i+1])>200)b=atoi(v[++i]);zwlr_virtual_pointer_v1_button(p,now(),b,dn);zwlr_virtual_pointer_v1_frame(p);wl_display_roundtrip(d);}
  else if(!strcmp(v[i],"sleep")){usleep(atoi(v[++i])*1000);}
  else {fprintf(stderr,"bad cmd %s\n",v[i]);return 2;}
 }
 return 0;}
